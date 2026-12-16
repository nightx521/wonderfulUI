<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, shallowRef, watch } from 'vue';
import { convertFileSrc, invoke, listen, type UnlistenFn } from '../../tauri-adapter.ts';
import { useAccountStore } from '../../stores/account.ts';
import { useStorageStore } from '../../stores/storage.ts';
import { useUiStore } from '../../stores/ui.ts';
import { useDetailStore } from '../../stores/detail.ts';
import { useDialogFocus } from '../../utils/dialog-focus.ts';
import { ownsTopModalLayer } from '../../utils/modal-layer.ts';
import { fmtBytes } from '../../utils/library-stats.ts';
import { agentCn, mapCn, modeCn } from '../../utils/filters.ts';
import WIcon from '../common/WIcon.vue';
import StorageFilters from './StorageFilters.vue';
import StorageDuplicates from './StorageDuplicates.vue';
import StarButton from './StarButton.vue';
import { useFilterStore } from '../../stores/filter.ts';
import { keywords, searchMatch, searchDetached } from '../../utils/video-search.ts';
import { placeMenuNearCursor } from '../../utils/context-menu.ts';
import StorageClip from './StorageClip.vue';
import {
  cleared, emptyFilter, filterItems, inScope, recommendedDuplicateSelection, reconcileDuplicateReport,
  recordKey, refKey, sortItems, storageRows, totalSize, unprotectedDuplicateGroups,
  type DupProgress, type DuplicateGroup, type DuplicateScanReport, type Inventory, type Order, type StorageAction,
  type StorageItem, type StorageReport, type StorageTab, type VideoRef,
} from '../../utils/storage.ts';

const storage = useStorageStore();
const account = useAccountStore();
const ui = useUiStore();
const detail = useDetailStore();
const filterStore = useFilterStore();
const query = ref('');
const noted = ref(false);
const menu = shallowRef<{ item: StorageItem; x: number; y: number } | null>(null);
const confirmStars = ref(false);
const request = storage.request!;
const dialog = ref<HTMLElement | null>(null);
const { onDialogTab } = useDialogFocus(dialog, () => !!storage.request, 'storage');
const snapshot = shallowRef<Inventory>({ items: [], days: 7 });
const now = ref(Date.now());
const tabs: Record<StorageTab, string> = { library: '全部视频', favorites: '我的收藏', duplicates: '重复检测', bin: '回收站' };
const verbs = { trash: '移入回收站', restore: '还原', purge: '彻底删除', favorite: '收藏', unfavorite: '取消收藏' };
const tab = ref(request.tab);
const filters = ref(emptyFilter());
const order = ref<Order>(tab.value === 'bin' ? 'expiry' : 'largest');
const matchScope = shallowRef(request.scope ? new Set(request.scope) : null);
const scope = computed(() => tab.value === 'library' ? matchScope.value : null);
const filterBar = ref<InstanceType<typeof StorageFilters> | null>(null);
const maximized = ref(false);
const saving = ref(false);
const busy = ref(false);
const loading = ref(false);
const error = ref('');
const feedback = ref('');
const failures = ref<string[]>([]);
const pending = shallowRef<{ action: StorageAction; items: StorageItem[]; emptyAll: boolean; unprotectedGroups?: number } | null>(null);
const pendingStars = computed(() => pending.value?.items.filter(i => i.favorite) ?? []);
const dupReport = shallowRef<DuplicateScanReport | null>(null);
const dupScanning = ref(false);
const dupProgress = shallowRef<DupProgress | null>(null);
const dupSelected = ref(new Set<string>());
const preview = ref('');
const media = ref<HTMLVideoElement | null>(null);
const playingId = ref('');
const playing = computed(() => snapshot.value.items.find(i => i.id === playingId.value)
  ?? dupItems.value.find(i => i.id === playingId.value));
const playlist = shallowRef<string[]>([]);
const position = computed(() => playlist.value.indexOf(playingId.value));
const selected = ref(new Set<string>());
const progress = ref(0);
const page = ref(1);
const pageSize = 60;
const list = ref<HTMLElement | null>(null);
const bin = computed(() => tab.value === 'bin');
const isDuplicates = computed(() => tab.value === 'duplicates');
const inBin = computed(() => snapshot.value.items.filter(v => v.deletedAt));
const available = computed(() => snapshot.value.items.filter(v => !v.deletedAt));
const favorites = computed(() => available.value.filter(v => v.favorite));
const dupItems = computed(() => dupReport.value?.groups.flatMap(g => g.items) ?? []);
const selectedDupItems = computed(() => dupItems.value.filter(i => !i.problem && dupSelected.value.has(i.id)));
const unprotectedGroups = computed(() => dupReport.value
  ? unprotectedDuplicateGroups(dupReport.value.groups, dupSelected.value) : 0);
const dupProtectedStars = computed(() => dupItems.value.filter(i => i.favorite && !dupSelected.value.has(i.id)).length);
const library = computed(() => new Map(account.matches.map(m => [recordKey(m), m])));
const currentMatch = computed(() => request.wholeMatch && scope.value && request.scope?.[0]
  ? library.value.get(request.scope[0]) : null);
const rows = computed(() => {
  const source = bin.value ? inBin.value : tab.value === 'favorites' ? favorites.value : available.value;
  const terms = keywords(query.value);
  return storageRows(source.filter(item => {
    if (noted.value && !item.note) return false;
    if (!inScope(item, scope.value, request.kinds)) return false;
    if (scope.value && request.paths && !item.refs.every(r => request.paths!.has(r.path))) return false;
    if (!terms.length) return true;
    return item.refs.every(r => {
      const m = library.value.get(refKey(r));
      if (!m) {
        const former = filterStore.context.accounts.get(r.account)?.formerNames ?? [];
        return searchDetached(terms, [item.note || '', item.name, r.kind, r.map || '', accountName(r), ...former]);
      }
      const video = m.videos.find(v => v.video_id === r.videoId && v.video_src === r.path);
      return !!searchMatch(m, terms, filterStore.context, {
        path: r.path, note: item.note, kind: r.kind, name: video?.video_name || item.name,
      });
    });
  }), library.value);
});
const filtered = computed(() => filterItems(rows.value, filters.value));
const visible = computed(() => sortItems(filtered.value, order.value));
const shown = computed(() => visible.value.slice((page.value - 1) * pageSize, page.value * pageSize));
const pages = computed(() => Math.max(1, Math.ceil(visible.value.length / pageSize)));
const selectable = (v: StorageItem) => !v.problem;
const candidates = computed(() => filtered.value.map(r => r.item).filter(selectable));
const protectedCount = computed(() => filtered.value.filter(r => r.item.favorite && !selected.value.has(r.item.id)).length);
const unstarred = computed(() => selectedItems.value.filter(i => !i.favorite));
const selectedItems = computed(() => candidates.value.filter(v => selected.value.has(v.id)));
const visibleSize = computed(() => totalSize(filtered.value.map(r => r.item)));
const blocked = computed(() => inBin.value.filter(i => i.problem).length);
const count = computed<Record<StorageTab, number | null>>(() => ({
  library: available.value.length,
  favorites: favorites.value.length,
  duplicates: dupReport.value ? dupReport.value.duplicateFiles : null,
  bin: inBin.value.length,
}));
const sum = computed(() => totalSize(available.value) + totalSize(inBin.value));
const accountName = (r: VideoRef) => account.accountLabels.get(r.account) || '历史账户';
const date = (ms: number) => ms ? new Date(ms).toLocaleString('zh-CN', { hour12: false, year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit' }) : '日期未知';
function label(r: VideoRef) {
  const match = library.value.get(refKey(r));
  return [accountName(r), match ? mapCn(match) : r.map, date(r.time)].filter(Boolean).join(' · ');
}
function resetSelection() {
  selected.value = new Set();
  page.value = 1;
  if (list.value) list.value.scrollTop = 0;
}
watch([filters, query, noted], resetSelection, { deep: true, flush: 'sync' });
watch(page, () => { if (list.value) list.value.scrollTop = 0; });
watch(pages, n => { if (page.value > n) page.value = n; });
function changeTab(next: StorageTab) {
  if (tab.value === next) return;
  tab.value = next;
  query.value = '';
  noted.value = false;
  filters.value = emptyFilter();
  order.value = next === 'bin' ? 'expiry' : 'largest';
}
function clearScope() {
  matchScope.value = null;
  filters.value = emptyFilter();
}
function toggleAll(invert = false) {
  const before = selected.value;
  selected.value = new Set(candidates.value.filter(v => {
    if (tab.value === 'library' && v.favorite) return before.has(v.id);
    return !invert || !before.has(v.id);
  }).map(v => v.id));
}
function select(item: StorageItem) {
  if (!selectable(item)) return;
  if (selected.value.has(item.id)) selected.value.delete(item.id);
  else selected.value.add(item.id);
}
function selectDup(item: StorageItem) {
  if (!selectable(item)) return;
  const next = new Set(dupSelected.value);
  if (next.has(item.id)) next.delete(item.id);
  else next.add(item.id);
  dupSelected.value = next;
}
function syncDuplicates() {
  if (!dupReport.value) return;
  const next = reconcileDuplicateReport(dupReport.value, snapshot.value.items);
  dupReport.value = next;
  const valid = new Set(next.groups.flatMap(g => g.items.map(i => i.id)));
  dupSelected.value = new Set([...dupSelected.value].filter(id => valid.has(id)));
}
async function scanDuplicates() {
  if (dupScanning.value || busy.value || loading.value || saving.value) return;
  dupScanning.value = true;
  dupProgress.value = null;
  error.value = '';
  try {
    const report = await invoke<DuplicateScanReport>('storage_scan_duplicates');
    if (disposed) return;
    dupReport.value = report;
    dupSelected.value = recommendedDuplicateSelection(report.groups);
  } catch {
    if (!disposed) error.value = '重复视频检测失败，请检查磁盘后重试。';
  } finally {
    dupScanning.value = false;
  }
}
function cancelDuplicateScan() {
  void invoke('storage_cancel_duplicates').catch(() => {});
}
function applySuggestedDuplicates() {
  if (!dupReport.value) return;
  dupSelected.value = recommendedDuplicateSelection(dupReport.value.groups);
}
function selectDuplicateGroup(group: DuplicateGroup) {
  dupSelected.value = recommendedDuplicateSelection([group]);
}
function updateStars(ids: Set<string>, value: boolean) {
  snapshot.value = { ...snapshot.value, items: snapshot.value.items.map(i =>
    ids.has(i.id) ? { ...i, favorite: value } : i) };
  syncDuplicates();
}
async function setStars(items: StorageItem[], value: boolean) {
  if (saving.value || loading.value || !items.length) return;
  const ids = new Set(items.map(i => i.id));
  const selection = selected.value;
  const previous = new Set(selection);
  const previousPage = page.value;
  const scroll = list.value?.scrollTop ?? 0;
  saving.value = true;
  error.value = '';
  updateStars(ids, value);
  for (const id of ids) selected.value.delete(id);
  if (value && dupSelected.value.size) {
    dupSelected.value = new Set([...dupSelected.value].filter(id => !ids.has(id)));
  }
  try {
    const action = value ? 'favorite' : 'unfavorite';
    const report = await invoke<StorageReport>('storage_apply', { action, ids: [...ids] });
    if (report.done !== ids.size) throw new Error();
    storage.updateMarks(snapshot.value.items, true);
  } catch {
    updateStars(ids, !value);
    // A batch can partially succeed. Reconcile it without discarding unrelated choices.
    try { snapshot.value = await invoke<Inventory>('storage_inventory'); } catch { /* Keep last known state. */ }
    syncDuplicates();
    storage.updateMarks(snapshot.value.items, true);
    if (selected.value === selection) {
      for (const v of candidates.value) if (previous.has(v.id) && ids.has(v.id) && (tab.value !== 'library' || !v.favorite)) selected.value.add(v.id);
      page.value = Math.min(previousPage, pages.value);
      await nextTick();
      if (list.value) list.value.scrollTop = scroll;
    }
    error.value = '收藏未全部保存，请刷新后重试。';
  } finally { saving.value = false; }
}
function focusDialog() { void nextTick(() => dialog.value?.focus()); }
let savedOffset = 0;
function review(action: StorageAction, items: StorageItem[], unprotected = 0) {
  if (saving.value || busy.value || dupScanning.value || (loading.value && !request.path)) return;
  savedOffset = list.value?.scrollTop ?? 0;
  confirmStars.value = false;
  const targets = items.filter(i => !i.problem);
  if (!targets.length) { error.value = '没有可操作的视频，请检查文件状态。'; return; }
  pending.value = {
    action,
    items: targets,
    emptyAll: action === 'purge' && items === inBin.value,
    unprotectedGroups: unprotected > 0 ? unprotected : undefined,
  };
  error.value = '';
  focusDialog();
}

async function refresh(initial = false) {
  loading.value = true;
  error.value = '';
  try {
    snapshot.value = await invoke<Inventory>('storage_inventory');
    storage.updateMarks(snapshot.value.items, true);
    syncDuplicates();
    now.value = Date.now();
    resetSelection();
    if (initial && request.wholeMatch) toggleAll();
    if (initial && request.path) {
      const item = available.value.find(v => v.refs.some(r => r.path === request.path));
      if (!item || item.problem) error.value = item?.problem ?? '未找到视频，请刷新资料库。';
      else review('trash', [item]);
    }
  } catch { error.value = '未能读取视频清单，请检查磁盘后重试。'; }
  finally { loading.value = false; }
}

async function syncLibrary() {
  const key = detail.selectedMatch && recordKey(detail.selectedMatch);
  await account.loadLibrary();
  if (key) {
    const match = library.value.get(key);
    detail.selectMatch(match && (storage.showCleared || !cleared(match)) ? match : null);
    if (detail.selectedMatch) void detail.fetchRounds();
  }
}

async function undo() {
  if (loading.value || saving.value) return;
  loading.value = true;
  feedback.value = await storage.undo();
  failures.value = [];
  await refresh();
}
async function commit(choice?: 'include' | 'skip') {
  if (!pending.value || busy.value) return;
  const { action } = pending.value;
  const stars = pendingStars.value;
  if (action === 'trash' && stars.length && !choice) {
    confirmStars.value = true;
    focusDialog();
    return;
  }
  if (choice && !confirmStars.value) return;
  const items = pending.value.items.filter(i => choice !== 'skip' || !i.favorite);
  if (!items.length) return;
  if (choice === 'skip') pending.value = { ...pending.value, items };
  busy.value = true;
  progress.value = 0;
  feedback.value = '';
  failures.value = [];
  let result: StorageReport | null = null;
  try {
    result = await invoke<StorageReport>('storage_apply', {
      action, ids: items.map(i => i.id),
      ...(choice === 'include' ? { confirmedFavorites: stars.map(i => i.id) } : {}),
    });
    failures.value = result.failures;
    const size = action === 'purge' ? '，已清理 ' + fmtBytes(result.bytes) : ' · ' + fmtBytes(result.bytes);
    feedback.value = (result.cancelled ? '已停止 · ' : '') + verbs[action] + ' ' + result.done + ' 个视频' + size;
  } catch { failures.value = ['操作中断，请刷新后核对文件状态。']; }
  try {
    if (action === 'trash' || action === 'restore') await syncLibrary();
  } catch { failures.value.push('列表刷新失败，请重新打开应用。'); }
  pending.value = null;
  confirmStars.value = false;
  await refresh();
  if (action === 'trash' && result?.movedIds?.length) storage.offerUndo(result.movedIds, feedback.value);
  if (action !== 'trash' && storage.undoBatch) {
    const affected = new Set(items.map(i => i.id));
    if (storage.undoBatch.ids.some(id => affected.has(id))) storage.offerUndo([], '');
  }
  busy.value = false;
  if (request.path && result?.done && !failures.value.length && !error.value) {
    if (!storage.undoBatch) ui.showToast(feedback.value);
    storage.request = null;
  }
  else focusDialog();
}

function edit(item: StorageItem) {
  menu.value = null;
  if (loading.value || saving.value) return;
  media.value?.pause();
  storage.editing = { item, onSaved(note) {
    snapshot.value = { ...snapshot.value, items: snapshot.value.items.map(v =>
      v.id === item.id ? { ...v, note } : v) };
    syncDuplicates();
    if (!visible.value.some(row => row.item.id === item.id)) selected.value.delete(item.id);
  } };
}
function openMenu(e: MouseEvent, item: StorageItem) {
  const pos = placeMenuNearCursor({ x: e.clientX, y: e.clientY }, { width: 174, height: 170 },
    { width: window.innerWidth, height: window.innerHeight });
  menu.value = { item, ...pos };
}
function dismissMenu(e: Event) {
  if (!(e.target as Element)?.closest?.('.clip-menu')) menu.value = null;
}

function step(delta: number) {
  const id = playlist.value[position.value + delta];
  const next = id && (snapshot.value.items.find(v => v.id === id) ?? dupItems.value.find(v => v.id === id));
  if (next) void play(next);
}
async function play(item: StorageItem) {
  if (loading.value || item.problem || saving.value || busy.value) return;
  if (!preview.value) {
    savedOffset = list.value?.scrollTop ?? 0;
    playlist.value = isDuplicates.value
      ? dupItems.value.filter(i => !i.problem).map(i => i.id)
      : visible.value.filter(r => !r.item.problem).map(r => r.item.id);
  }
  media.value?.pause();
  loading.value = true;
  error.value = '';
  try {
    const path = item.deletedAt ? await invoke<string>('storage_preview', { id: item.id }) : item.refs[0]!.path;
    playingId.value = item.id;
    preview.value = convertFileSrc(path);
    focusDialog();
  } catch { error.value = '预览失败，文件不可用或已变化。'; }
  finally { loading.value = false; }
}
function close() {
  if (busy.value || saving.value || loading.value) return;
  error.value = '';
  if (preview.value) {
    playingId.value = '';
    preview.value = '';
    void invoke('storage_preview', { id: null }).catch(() => {});
  } else if (pending.value && !request.path) pending.value = null;
  else {
    if (dupScanning.value) cancelDuplicateScan();
    storage.request = null;
  }
  void nextTick(() => { if (list.value) list.value.scrollTop = savedOffset; });
  focusDialog();
}
function escape(event: KeyboardEvent) {
  if (!ownsTopModalLayer('storage') || event.isComposing) return;
  if (event.key === 'Escape') {
    event.stopPropagation();
    event.preventDefault();
    if (menu.value) menu.value = null;
    else if (!filterBar.value?.dismiss()) close();
    return;
  }
  const video = media.value;
  const item = playing.value;
  if (!video || !item || event.altKey || event.ctrlKey || event.metaKey || loading.value || saving.value) return;
  const key = event.key.toLowerCase();
  if (!['arrowup', 'arrowdown', 'arrowleft', 'arrowright', ' ', 'f'].includes(key)) return;
  event.preventDefault();
  event.stopPropagation();
  if (event.repeat && !['arrowleft', 'arrowright'].includes(key)) return;
  if (key === 'arrowup' || key === 'arrowdown') step(key === 'arrowup' ? -1 : 1);
  if (key === 'arrowleft' || key === 'arrowright') {
    video.currentTime = Math.min(video.duration || Infinity, Math.max(0, video.currentTime + (key === 'arrowleft' ? -5 : 5)));
  }
  if (key === 'f' && !item.deletedAt) void setStars([item], !item.favorite);
  if (key === ' ') {
    if (video.paused) void video.play().catch(() => { error.value = '无法播放此视频。'; });
    else video.pause();
  }
}
const listeners: UnlistenFn[] = [];
let disposed = false;
let timer = 0;
onMounted(async () => {
  timer = window.setInterval(() => { now.value = Date.now(); }, 60_000);
  window.addEventListener('keydown', escape, true);
  document.addEventListener('pointerdown', dismissMenu, true);
  void refresh(true);
  for (const unsubscribe of await Promise.all([
    listen<number>('wui://storage-progress', e => { progress.value = e.payload; }),
    listen<DupProgress>('wui://storage-dup-progress', e => { dupProgress.value = e.payload; }),
    listen<number>('wui://storage-expired', () => {
      if (bin.value && !busy.value && !loading.value && !pending.value && !preview.value && !storage.editing) void refresh();
    }),
  ])) {
    if (disposed) unsubscribe(); else listeners.push(unsubscribe);
  }
});
onUnmounted(() => {
  disposed = true;
  if (dupScanning.value) cancelDuplicateScan();
  if (preview.value) void invoke('storage_preview', { id: null }).catch(() => {});
  window.clearInterval(timer);
  window.removeEventListener('keydown', escape, true);
  document.removeEventListener('pointerdown', dismissMenu, true);
  listeners.forEach(fn => fn());
});
</script>

<template>
  <Teleport to="body">
    <div class="storage-backdrop" @mousedown.self="close">
      <section ref="dialog" class="manager" :class="{ review: pending, maximized: maximized && !pending, compact: currentMatch && !pending && !maximized && !preview }" role="dialog" aria-modal="true"
        aria-labelledby="storage-title" tabindex="-1" @keydown.tab="onDialogTab">
        <header>
          <h2 id="storage-title">{{ preview ? '视频预览' : pending ? (confirmStars ? '确认移入收藏视频' : pending.emptyAll ? '清空整个回收站' : verbs[pending.action]) : currentMatch ? '管理本局视频' : '视频管理' }}</h2>
          <span v-if="!pending && !preview && !currentMatch" class="sub">本机文件 · {{ fmtBytes(sum) }}</span>
          <button v-if="!pending" type="button" class="icon push" :aria-label="maximized ? '还原窗口' : '最大化'"
            :title="maximized ? '还原窗口' : '最大化'" @click="maximized = !maximized">
            <WIcon :icon="maximized ? 'ph:arrows-in' : 'ph:arrows-out'" :size="17" />
          </button>
          <button type="button" class="icon close storage-manager-close" :class="{ push: pending }" :disabled="busy || loading || saving" aria-label="关闭" @click="close"><WIcon icon="ph:x" :size="17" /></button>
        </header>
        <template v-if="preview">
          <video ref="media" :key="playingId" :src="preview" controls autoplay controlslist="nodownload" @error="error = '浏览器无法解码此视频。'" />
          <footer v-if="playing" class="preview-bar">
            <button title="上一个 ↑" :disabled="!position || saving || loading" @click="step(-1)">上一个</button>
            <span>{{ position + 1 }} / {{ playlist.length }}</span>
            <button title="下一个 ↓" :disabled="position + 1 >= playlist.length || saving || loading" @click="step(1)">下一个</button>
            <span class="sub">空格 播放 / 暂停 · ← → 5 秒{{ bin ? '' : ' · F 收藏' }}</span>
            <span class="preview-title push" :title="playing.note || playing.name">{{ playing.note || playing.refs[0]?.kind }}</span>
            <button :disabled="saving || loading" @click="edit(playing)">{{ playing.note ? '编辑备注' : '添加备注' }}</button>
            <StarButton v-if="!bin" :active="playing.favorite" :disabled="saving || loading" @click="setStars([playing], !playing.favorite)" />
          </footer>
        </template>
        <template v-else-if="pending">
          <div class="notice">
            <strong>{{ pending.items.length }} 个视频 · {{ fmtBytes(totalSize(pending.items)) }}</strong>
            <p v-if="pendingStars.length && pending.action !== 'restore'" class="warn" role="alert">
              包含 {{ pendingStars.length }} 个收藏视频。{{ pending.action === 'trash' ? '还原会恢复收藏和备注，到期后将一并删除。' : '收藏和备注也将永久删除。' }}
            </p>
            <p v-if="pending.unprotectedGroups" class="warn" role="alert">
              其中有 {{ pending.unprotectedGroups }} 组重复视频未保留任何副本，确认后该组所有相同视频都会移入回收站。
            </p>
            <p v-if="pending.emptyAll" class="warn">将清空所有账户的回收站，包括被筛选隐藏的视频。</p>
            <p v-if="pending.action === 'trash'">
              将从原位置移走，ACLOS 中可能无法播放。可在 {{ snapshot.days }} 天内还原，到期后自动彻底删除。移入时不会释放空间。
            </p>
            <p v-else-if="pending.action === 'purge'" class="danger">文件将永久删除，无法撤销，也无法从 Windows 回收站找回。</p>
            <p v-else-if="pending.action === 'restore'">还原到原来的文件夹。遇到同名文件会跳过，不会覆盖。</p>
            <p v-if="pending.action === 'purge' && blocked" class="warn">回收站有 {{ blocked }} 个异常文件，将跳过。</p>
            <p v-if="pending.items.some(i => i.refs.length > 1)" class="warn">包含多个记录共用的文件，操作会影响所有关联记录。</p>
          </div>
          <ul class="file-list">
            <li v-for="item in pending.items" :key="item.id">
              <strong>{{ item.favorite ? '★ 收藏 · ' : '' }}{{ item.refs[0]?.kind }} · {{ fmtBytes(item.bytes) }}</strong>
              <div v-for="(r, index) in item.refs" :key="index" class="sub">{{ label(r) }}<br>{{ r.path }}</div>
            </li>
          </ul>
          <footer>
            <template v-if="busy">
              <progress :value="progress" :max="pending.items.length" />
              <span role="status">正在处理 {{ progress }} / {{ pending.items.length }}</span>
              <button @click="invoke('storage_cancel')">停止后续操作</button>
            </template>
            <template v-else>
              <button class="push" @click="close">取消</button>
              <template v-if="confirmStars">
                <button v-if="pendingStars.length < pending.items.length" @click="commit('skip')">跳过收藏</button>
                <button class="primary" @click="$event.detail < 2 && commit('include')">全部移入回收站</button>
              </template>
              <button v-else :class="pending.action === 'purge' ? 'permanent' : 'primary'" @click="commit()">确认{{ verbs[pending.action] }}</button>
            </template>
          </footer>
        </template>
        <template v-else>
          <div v-if="currentMatch" class="match-meta">
            <span>{{ agentCn(currentMatch) }} · {{ mapCn(currentMatch) }} · {{ modeCn(currentMatch) }}</span>
            <span>{{ account.accountLabels.get(currentMatch.openID) }} · {{ date(currentMatch.matches_time) }}</span>
            <button class="push" @click="clearScope">查看全部视频</button>
          </div>
          <template v-else>
            <nav aria-label="视频管理">
              <button v-for="(title, key) in tabs" :key="key" :aria-pressed="tab === key"
                :disabled="loading || saving || dupScanning" @click="changeTab(key)">
                {{ title }} <small v-if="count[key] !== null">{{ count[key] }}</small>
              </button>
              <button class="push" :disabled="loading || saving || dupScanning" @click="refresh()"><WIcon icon="ph:arrows-clockwise" :size="14" /> 刷新</button>
            </nav>
            <div class="capacity">
              <div class="meter" aria-hidden="true"><b :style="{ width: sum ? (totalSize(available) / sum * 100) + '%' : '0%' }" /><i v-if="inBin.length" /></div>
              <span>资料库 {{ fmtBytes(totalSize(available)) }}</span>
              <span class="warn">回收站占用 {{ fmtBytes(totalSize(inBin)) }}</span>
              <span class="push">{{ bin ? '到期后启动或运行时清理' : '新移入的视频保留 ' + snapshot.days + ' 天' }}</span>
            </div>
            <button v-if="scope" class="scope" title="解除对局和类型限制" @click="clearScope">
              {{ scope.size }} 局 · {{ request.kinds?.join('、') || '来自对局筛选' }} <WIcon icon="ph:x" :size="12" />
            </button>
          </template>
          <template v-if="isDuplicates">
            <div v-if="feedback || failures.length || storage.undoBatch" role="status" class="result">
              {{ storage.undoBatch?.message || feedback }}
              <button v-if="storage.undoBatch" class="undo" :disabled="loading || saving || dupScanning" @click="undo">撤销</button>
              <details v-if="failures.length"><summary>未完成 {{ failures.length }} 项，查看原因</summary>
                <div v-for="(failure, i) in failures" :key="i">{{ failure }}</div>
              </details>
            </div>
            <StorageDuplicates
              :report="dupReport"
              :scanning="dupScanning"
              :progress="dupProgress"
              :selected="dupSelected"
              :saving="saving"
              :loading="loading"
              :matches="library"
              :account-name="accountName"
              :date="date"
              @scan="scanDuplicates"
              @cancel="cancelDuplicateScan"
              @select="selectDup"
              @select-group="selectDuplicateGroup"
              @apply-suggested="applySuggestedDuplicates"
              @clear-selection="dupSelected = new Set()"
              @star="item => setStars([item], !item.favorite)"
              @edit="edit"
              @preview="play"
              @menu="openMenu"
            />
            <footer v-if="dupReport && dupReport.groups.length && !dupScanning">
              <span>已选 {{ selectedDupItems.length }} 个副本 · 预计可省 {{ fmtBytes(totalSize(selectedDupItems)) }}</span>
              <span v-if="unprotectedGroups" class="warn" role="alert">
                <WIcon icon="ph:warning" :size="13" /> 有 {{ unprotectedGroups }} 组未保留副本
              </span>
              <span v-else-if="dupProtectedStars" class="warn">
                <WIcon icon="ph:star-fill" :size="13" /> 已保护 {{ dupProtectedStars }} 个收藏
              </span>
              <button class="primary push" :disabled="!selectedDupItems.length || loading || saving"
                @click="review('trash', selectedDupItems, unprotectedGroups)">
                移入回收站{{ selectedDupItems.length ? ' · ' + selectedDupItems.length : '' }}
              </button>
            </footer>
          </template>
          <template v-else>
          <StorageFilters ref="filterBar" v-model:filters="filters" v-model:order="order"
            :rows="rows" :accounts="account.accountLabels" :bin="bin" :single="!!currentMatch" />
          <div class="toolbar">
            <button :disabled="loading || !candidates.length" @click="toggleAll()">全选</button>
            <button :disabled="loading || !candidates.length" @click="toggleAll(true)">反选</button>
            <button :disabled="!selected.size" @click="selected = new Set()">取消选择</button>
            <input v-model="query" class="clip-search" type="search" placeholder="搜索备注、视频、账户、英雄…" aria-label="搜索视频">
            <label class="only-noted"><input v-model="noted" type="checkbox">有备注</label>
            <span class="sub push" aria-live="polite">{{ filtered.length }} 个视频 · {{ fmtBytes(visibleSize) }}</span>
            <button v-if="bin" class="danger" :disabled="!inBin.length || loading" @click="review('purge', inBin)">清空回收站</button>
          </div>
          <div v-if="feedback || failures.length || storage.undoBatch" role="status" class="result">
            {{ storage.undoBatch?.message || feedback }}
            <button v-if="storage.undoBatch" class="undo" :disabled="loading || saving" @click="undo">撤销</button>
            <details v-if="failures.length"><summary>未完成 {{ failures.length }} 项，查看原因</summary>
              <div v-for="(failure, i) in failures" :key="i">{{ failure }}</div>
            </details>
          </div>
          <div ref="list" class="rows" :aria-busy="loading">
            <p v-if="loading" class="empty">正在核对本机视频…</p>
            <p v-else-if="!shown.length" class="empty">
              {{ bin && !inBin.length ? '回收站为空' : tab === 'favorites' && !favorites.length ? '还没有收藏视频' : '没有符合条件的视频' }}
            </p>
            <template v-else>
              <StorageClip v-for="row in shown" :key="row.item.id" :row="row" :single="!!currentMatch"
                :account="accountName(row.item.refs[0]!)" :date="date(row.item.refs[0]!.time)"
                :checked="selected.has(row.item.id)" :selectable="selectable(row.item)" :saving="saving" :now="now"
                @select="select(row.item)" @star="setStars([row.item], !row.item.favorite)"
                @edit="edit(row.item)" @menu="openMenu($event, row.item)"
                @preview="play(row.item)" @restore="review('restore', [row.item])" />
            </template>
          </div>
          <footer>
            <span>已选 {{ selectedItems.length }} 个 · {{ fmtBytes(totalSize(selectedItems)) }}</span>
            <span v-if="tab === 'library' && protectedCount" class="warn"><WIcon icon="ph:star-fill" :size="13" /> 已保护 {{ protectedCount }} 个收藏</span>
            <template v-if="pages > 1">
              <button :disabled="page === 1" @click="page--">上一页</button>{{ page }} / {{ pages }}
              <button :disabled="page === pages" @click="page++">下一页</button>
            </template>
            <template v-if="bin">
              <button class="push" :disabled="!selectedItems.length || loading" @click="review('restore', selectedItems)">还原所选</button>
              <button class="danger" :disabled="!selectedItems.length || loading" @click="review('purge', selectedItems)">彻底删除</button>
            </template>
            <template v-else>
              <button v-if="tab === 'favorites'" class="push" :disabled="!selectedItems.length || saving || loading" @click="setStars(selectedItems, false)">取消所选收藏</button>
              <button v-else class="push" :disabled="!unstarred.length || loading || saving" @click="setStars(unstarred, true)">收藏所选</button>
              <button class="primary" :disabled="!selectedItems.length || loading || saving" @click="review('trash', selectedItems)">移入回收站{{ selectedItems.length ? ' · ' + selectedItems.length : '' }}</button>
            </template>
          </footer>
          </template>
        </template>
        <div v-if="menu" class="clip-menu" role="menu" :style="{ left: menu.x + 'px', top: menu.y + 'px' }"
          @click="menu = null" @contextmenu.prevent>
          <button role="menuitem" :disabled="!!menu.item.problem" @click="play(menu.item)">预览</button>
          <button role="menuitem" @click="edit(menu.item)">{{ menu.item.note ? '编辑备注' : '添加备注' }}</button>
          <template v-if="!bin">
            <button role="menuitem" :disabled="!!menu.item.problem" @click="setStars([menu.item], !menu.item.favorite)">{{ menu.item.favorite ? '取消收藏' : '收藏' }}</button>
            <button role="menuitem" :disabled="!!menu.item.problem" class="danger" @click="review('trash', [menu.item])">移入回收站</button>
          </template>
          <button v-else role="menuitem" :disabled="!!menu.item.problem" @click="review('restore', [menu.item])">还原</button>
        </div>
        <div v-if="error" class="result danger" role="alert">{{ error }}</div>
      </section>
    </div>
  </Teleport>
</template>

<style scoped>
.storage-backdrop {
  position: fixed; inset: 0; z-index: 1350; display: grid; place-items: center;
  background: rgb(0 0 0 / 65%); padding: 18px;
}
.manager {
  width: min(1080px, 95vw); height: min(790px, 92vh); display: flex; flex-direction: column;
  color: var(--ink); font: 13px var(--font-sans); background: var(--surface);
  border: 1px solid var(--border); border-radius: 10px; box-shadow: 0 24px 90px #0009;
  overflow: hidden; outline: none;
}
.maximized { width: 100vw; height: 100vh; border: 0; border-radius: 0; }
.storage-backdrop:has(.maximized) { padding: 0; }
.compact { width: min(800px, 95vw); }
.match-meta { font-size: 12px; color: var(--ink-2); flex-wrap: wrap; border-bottom: 1px solid var(--border); }
.match-meta span:first-child { color: var(--ink); font-weight: var(--w-semibold); }
.review { width: min(570px, 94vw); height: auto; max-height: 85vh; }
header, nav, .match-meta, .toolbar, .capacity, footer {
  display: flex; align-items: center; gap: 10px;
}
header, nav, .match-meta, .toolbar, .capacity, footer, .notice, .result { padding: 10px 20px; flex-shrink: 0; }
header { padding-top: 16px; }
h2 { font-size: 18px; font-weight: var(--w-bold); margin: 0; }
button {
  display: inline-flex; align-items: center; gap: 5px;
  font: inherit; white-space: nowrap; color: var(--ink-2); cursor: pointer;
  padding: 6px 10px; border-radius: var(--radius); background: var(--surface-3); border: 1px solid transparent;
}
button:hover:enabled { color: var(--ink); border-color: var(--ink-4); }
button:disabled { opacity: .45; cursor: default; }
button:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; }
.icon { display: grid; place-items: center; width: 32px; height: 32px; padding: 0; background: none; }
.push { margin-left: auto; }
.sub, .capacity, .toolbar, .match-meta, footer { font-size: 12px; }
.sub, .capacity { color: var(--ink-2); }
.warn, summary { color: var(--warn); }
.danger { color: var(--accent-hi); }
.primary, .permanent { background: var(--accent); color: var(--accent-ink); font-weight: var(--w-semibold); }
.primary:hover:enabled, .permanent:hover:enabled { background: var(--accent-hi); }
nav { padding-block: 0; border-bottom: 1px solid var(--border); }
nav button { background: transparent; }
nav button[aria-pressed="true"] { border-bottom: 2px solid var(--accent); border-radius: 0; color: var(--ink); font-weight: var(--w-semibold); }
small { margin-left: 4px; color: var(--ink-2); font: 12px var(--font-mono); }
.capacity, .toolbar, footer { flex-wrap: wrap; }
.capacity { padding-block: 14px 2px; gap: 14px; }
.meter { height: 6px; border-radius: 4px; display: flex; overflow: hidden; width: 22%; background: var(--surface-3); }
.meter b { background: var(--ink-2); }
.meter i { background: var(--warn); flex: 1; }
.scope { margin: 10px 20px 0; align-self: flex-start; color: var(--ink); background: var(--accent-soft); }
.toolbar { gap: 6px; border-bottom: 1px solid var(--border); }
.rows, .file-list { flex: 1; min-height: 0; overflow: auto; background: var(--bg); }
.file-list { margin: 0; padding: 0 20px; list-style: none; flex: 0 1 auto; }
.file-list li { padding: 10px 0; line-height: 1.65; overflow-wrap: anywhere; user-select: text; }
li { border-bottom: 1px solid var(--border-soft); }
.notice { line-height: 1.75; color: var(--ink-2); }
.notice p { margin: 5px 0; }
.notice strong { font-size: 16px; }
.result { max-height: 100px; overflow: auto; user-select: text; }
summary { cursor: pointer; }
footer { background: var(--surface-2); padding-block: 14px; border-top: 1px solid var(--border); }
progress { flex: 1; accent-color: var(--accent); }
.empty { text-align: center; padding: 45px; color: var(--ink-2); }
video { width: 100%; flex: 1; min-height: 0; background: black; }
.clip-search { margin-left: 8px; width: clamp(180px, 24vw, 300px); font: inherit; color: var(--ink); background: var(--bg); border: 1px solid var(--border); padding: 7px 10px; border-radius: var(--radius); color-scheme: dark; }
.clip-search:focus { outline: 1px solid var(--accent); }
.only-noted { display: flex; gap: 4px; align-items: center; cursor: pointer; color: var(--ink-2); }
.only-noted input { accent-color: var(--accent); }
.clip-menu { z-index: 4; position: fixed; display: grid; width: 170px; padding: 6px; background: var(--surface-2); box-shadow: 0 8px 30px #0009; border-radius: 8px; border: 1px solid var(--border); }
.clip-menu button { height: 35px; background: transparent; }
.clip-menu button:hover { background: var(--surface-3); }
.preview-title { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; max-width: 24%; }
.undo { margin-left: 12px; color: var(--accent-hi); }
</style>
