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
import StorageClip from './StorageClip.vue';
import {
  cleared, emptyFilter, filterItems, inScope, recordKey, refKey, sortItems, storageRows, totalSize,
  type Inventory, type Order, type StorageAction, type StorageItem, type StorageReport,
  type StorageTab, type VideoRef,
} from '../../utils/storage.ts';

const storage = useStorageStore();
const account = useAccountStore();
const ui = useUiStore();
const detail = useDetailStore();
const request = storage.request!;
const dialog = ref<HTMLElement | null>(null);
const { onDialogTab } = useDialogFocus(dialog, () => !!storage.request, 'storage');
const snapshot = shallowRef<Inventory>({ items: [], days: 7 });
const now = ref(Date.now());
const tabs = { library: '全部视频', favorites: '我的收藏', bin: '回收站' };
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
const pending = shallowRef<{ action: StorageAction; items: StorageItem[]; emptyAll: boolean } | null>(null);
const preview = ref('');
const selected = ref(new Set<string>());
const progress = ref(0);
const page = ref(1);
const pageSize = 60;
const list = ref<HTMLElement | null>(null);
const bin = computed(() => tab.value === 'bin');
const inBin = computed(() => snapshot.value.items.filter(v => v.deletedAt));
const available = computed(() => snapshot.value.items.filter(v => !v.deletedAt));
const favorites = computed(() => available.value.filter(v => v.favorite));
const library = computed(() => new Map(account.matches.map(m => [recordKey(m), m])));
const currentMatch = computed(() => request.wholeMatch && scope.value && request.scope?.[0]
  ? library.value.get(request.scope[0]) : null);
const rows = computed(() => {
  const source = bin.value ? inBin.value : tab.value === 'favorites' ? favorites.value : available.value;
  return storageRows(source.filter(item => inScope(item, scope.value, request.kinds)), library.value);
});
const filtered = computed(() => filterItems(rows.value, filters.value));
const visible = computed(() => sortItems(filtered.value, order.value));
const shown = computed(() => visible.value.slice((page.value - 1) * pageSize, page.value * pageSize));
const pages = computed(() => Math.max(1, Math.ceil(visible.value.length / pageSize)));
const selectable = (v: StorageItem) => !v.problem && (tab.value !== 'library' || !v.favorite);
const candidates = computed(() => filtered.value.map(r => r.item).filter(selectable));
const protectedCount = computed(() => filtered.value.filter(r => r.item.favorite).length);
const selectedItems = computed(() => candidates.value.filter(v => selected.value.has(v.id)));
const visibleSize = computed(() => totalSize(filtered.value.map(r => r.item)));
const blocked = computed(() => inBin.value.filter(i => i.problem).length);
const count = computed(() => ({ library: available.value.length, favorites: favorites.value.length, bin: inBin.value.length }));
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
watch(filters, resetSelection, { deep: true, flush: 'sync' });
watch(page, () => { if (list.value) list.value.scrollTop = 0; });
watch(pages, n => { if (page.value > n) page.value = n; });
function changeTab(next: StorageTab) {
  if (tab.value === next) return;
  tab.value = next;
  filters.value = emptyFilter();
  order.value = next === 'bin' ? 'expiry' : 'largest';
}
function clearScope() {
  matchScope.value = null;
  filters.value = emptyFilter();
}
function toggleAll(invert = false) {
  selected.value = new Set(candidates.value.filter(v => !invert || !selected.value.has(v.id)).map(v => v.id));
}
function select(item: StorageItem) {
  if (!selectable(item)) return;
  if (selected.value.has(item.id)) selected.value.delete(item.id);
  else selected.value.add(item.id);
}
function updateStars(ids: Set<string>, value: boolean) {
  snapshot.value = { ...snapshot.value, items: snapshot.value.items.map(i =>
    ids.has(i.id) ? { ...i, favorite: value } : i) };
}
async function setStars(items: StorageItem[], value: boolean) {
  if (saving.value || !items.length) return;
  const ids = new Set(items.map(i => i.id));
  const selection = selected.value;
  const previous = new Set(selection);
  const previousPage = page.value;
  const scroll = list.value?.scrollTop ?? 0;
  saving.value = true;
  error.value = '';
  updateStars(ids, value);
  for (const id of ids) selected.value.delete(id);
  try {
    const action = value ? 'favorite' : 'unfavorite';
    const report = await invoke<StorageReport>('storage_apply', { action, ids: [...ids] });
    if (report.done !== ids.size) throw new Error();
    if (request.path) {
      ui.showToast(value ? '已收藏' : '已取消收藏');
      storage.request = null;
    }
  } catch {
    updateStars(ids, !value);
    // A batch can partially succeed. Reconcile it without discarding unrelated choices.
    try { snapshot.value = await invoke<Inventory>('storage_inventory'); } catch { /* Keep last known state. */ }
    if (selected.value === selection) {
      for (const v of candidates.value) if (previous.has(v.id) && ids.has(v.id)) selected.value.add(v.id);
      page.value = Math.min(previousPage, pages.value);
      await nextTick();
      if (list.value) list.value.scrollTop = scroll;
    }
    error.value = '收藏未全部保存，请刷新后重试。';
  } finally { saving.value = false; }
}
function focusDialog() { void nextTick(() => dialog.value?.focus()); }
let savedOffset = 0;
function review(action: StorageAction, items: StorageItem[]) {
  if (saving.value || (loading.value && !request.path)) return;
  savedOffset = list.value?.scrollTop ?? 0;
  const targets = items.filter(i => !i.problem && (action !== 'trash' || !i.favorite));
  if (!targets.length) { error.value = '没有可操作的视频，请检查收藏保护或文件状态。'; return; }
  pending.value = { action, items: targets, emptyAll: action === 'purge' && items === inBin.value };
  error.value = '';
  focusDialog();
}

async function refresh(initial = false) {
  loading.value = true;
  error.value = '';
  try {
    snapshot.value = await invoke<Inventory>('storage_inventory');
    now.value = Date.now();
    resetSelection();
    if (initial && request.wholeMatch) toggleAll();
    if (initial && request.path) {
      const item = available.value.find(v => v.refs.some(r => r.path === request.path));
      if (!item || item.problem) error.value = item?.problem ?? '未找到视频，请刷新资料库。';
      else if (request.intent === 'trash' && item.favorite) error.value = '已保护收藏视频，请先取消收藏。';
      else if (request.intent === 'star') await setStars([item], !item.favorite);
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

async function commit() {
  if (!pending.value || busy.value) return;
  const { action, items } = pending.value;
  busy.value = true;
  progress.value = 0;
  feedback.value = '';
  failures.value = [];
  let result: StorageReport | null = null;
  try {
    result = await invoke<StorageReport>('storage_apply', { action, ids: items.map(i => i.id) });
    failures.value = result.failures;
    const size = action === 'purge' ? '，已清理 ' + fmtBytes(result.bytes) : '';
    feedback.value = (result.cancelled ? '已停止 · ' : '') + verbs[action] + ' ' + result.done + ' 个视频' + size;
  } catch { failures.value = ['操作中断，请刷新后核对文件状态。']; }
  try {
    if (action === 'trash' || action === 'restore') await syncLibrary();
  } catch { failures.value.push('列表刷新失败，请重新打开应用。'); }
  pending.value = null;
  await refresh();
  busy.value = false;
  if (request.path && result?.done && !failures.value.length && !error.value) {
    ui.showToast(feedback.value);
    storage.request = null;
  }
  else focusDialog();
}

async function play(item: StorageItem) {
  if (loading.value || item.problem || saving.value) return;
  savedOffset = list.value?.scrollTop ?? 0;
  loading.value = true;
  error.value = '';
  try {
    const path = item.deletedAt ? await invoke<string>('storage_preview', { id: item.id }) : item.refs[0]!.path;
    preview.value = convertFileSrc(path);
    focusDialog();
  } catch { error.value = '预览失败，文件不可用或已变化。'; }
  finally { loading.value = false; }
}
function close() {
  if (busy.value || saving.value || loading.value) return;
  error.value = '';
  if (preview.value) {
    preview.value = '';
    void invoke('storage_preview', { id: null }).catch(() => {});
  } else if (pending.value && !request.path) pending.value = null;
  else storage.request = null;
  void nextTick(() => { if (list.value) list.value.scrollTop = savedOffset; });
  focusDialog();
}
function escape(event: KeyboardEvent) {
  if (event.key === 'Escape' && ownsTopModalLayer('storage')) {
    event.stopPropagation();
    event.preventDefault();
    if (!filterBar.value?.dismiss()) close();
  }
}
const listeners: UnlistenFn[] = [];
let disposed = false;
let timer = 0;
onMounted(async () => {
  timer = window.setInterval(() => { now.value = Date.now(); }, 60_000);
  window.addEventListener('keydown', escape, true);
  void refresh(true);
  for (const unsubscribe of await Promise.all([
    listen<number>('wui://storage-progress', e => { progress.value = e.payload; }),
    listen<number>('wui://storage-expired', () => {
      if (bin.value && !busy.value && !loading.value && !pending.value && !preview.value) void refresh();
    }),
  ])) {
    if (disposed) unsubscribe(); else listeners.push(unsubscribe);
  }
});
onUnmounted(() => {
  disposed = true;
  if (preview.value) void invoke('storage_preview', { id: null }).catch(() => {});
  window.clearInterval(timer);
  window.removeEventListener('keydown', escape, true);
  listeners.forEach(fn => fn());
});
</script>

<template>
  <Teleport to="body">
    <div class="storage-backdrop" @mousedown.self="close">
      <section ref="dialog" class="manager" :class="{ review: pending, maximized: maximized && !pending, compact: currentMatch && !pending && !maximized && !preview }" role="dialog" aria-modal="true"
        aria-labelledby="storage-title" tabindex="-1" @keydown.tab="onDialogTab">
        <header>
          <h2 id="storage-title">{{ preview ? '视频预览' : pending ? (pending.emptyAll ? '清空整个回收站' : verbs[pending.action]) : currentMatch ? '管理本局视频' : '视频管理' }}</h2>
          <span v-if="!pending && !preview && !currentMatch" class="sub">本机文件 · {{ fmtBytes(sum) }}</span>
          <button v-if="!pending" type="button" class="icon push" :aria-label="maximized ? '还原窗口' : '最大化'"
            :title="maximized ? '还原窗口' : '最大化'" @click="maximized = !maximized">
            <WIcon :icon="maximized ? 'ph:arrows-in' : 'ph:arrows-out'" :size="17" />
          </button>
          <button type="button" class="icon close" :class="{ push: pending }" :disabled="busy || loading || saving" aria-label="关闭" @click="close"><WIcon icon="ph:x" :size="17" /></button>
        </header>
        <template v-if="preview">
          <video :src="preview" controls autoplay controlslist="nodownload" @error="error = '浏览器无法解码此视频。'" />
        </template>
        <template v-else-if="pending">
          <div class="notice">
            <strong>{{ pending.items.length }} 个视频 · {{ fmtBytes(totalSize(pending.items)) }}</strong>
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
              <strong>{{ item.refs[0]?.kind }} · {{ fmtBytes(item.bytes) }}</strong>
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
              <button :class="pending.action === 'purge' ? 'permanent' : 'primary'" @click="commit">确认{{ verbs[pending.action] }}</button>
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
                :disabled="loading || saving" @click="changeTab(key)">{{ title }} <small>{{ count[key] }}</small></button>
              <button class="push" :disabled="loading || saving" @click="refresh()"><WIcon icon="ph:arrows-clockwise" :size="14" /> 刷新</button>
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
          <StorageFilters ref="filterBar" v-model:filters="filters" v-model:order="order"
            :rows="rows" :accounts="account.accountLabels" :bin="bin" :single="!!currentMatch" />
          <div class="toolbar">
            <button :disabled="loading || !candidates.length" @click="toggleAll()">全选</button>
            <button :disabled="loading || !candidates.length" @click="toggleAll(true)">反选</button>
            <button :disabled="!selected.size" @click="selected = new Set()">取消选择</button>
            <span class="sub push" aria-live="polite">{{ filtered.length }} 个视频 · {{ fmtBytes(visibleSize) }}</span>
            <button v-if="bin" class="danger" :disabled="!inBin.length || loading" @click="review('purge', inBin)">清空回收站</button>
          </div>
          <div v-if="feedback || failures.length" role="status" class="result">
            {{ feedback }}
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
            <button v-else-if="tab === 'favorites'" class="push" :disabled="!selectedItems.length || saving" @click="setStars(selectedItems, false)">取消所选收藏</button>
            <template v-else>
              <button class="push" :disabled="!selectedItems.length || loading || saving" @click="setStars(selectedItems, true)">收藏所选</button>
              <button class="primary" :disabled="!selectedItems.length || loading || saving" @click="review('trash', selectedItems)">移入回收站{{ selectedItems.length ? ' · ' + selectedItems.length : '' }}</button>
            </template>
          </footer>
        </template>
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
</style>
