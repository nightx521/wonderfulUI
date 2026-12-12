<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, reactive, ref, shallowRef, watch } from 'vue';
import { convertFileSrc, invoke, listen, type UnlistenFn } from '../../tauri-adapter.ts';
import { useAccountStore } from '../../stores/account.ts';
import { useStorageStore } from '../../stores/storage.ts';
import { useUiStore } from '../../stores/ui.ts';
import { useDetailStore } from '../../stores/detail.ts';
import { useDialogFocus } from '../../utils/dialog-focus.ts';
import { ownsTopModalLayer } from '../../utils/modal-layer.ts';
import { fmtBytes } from '../../utils/library-stats.ts';
import { mapCn } from '../../utils/filters.ts';
import {
  filterItems, protectedMatch, recordKey, refKey, totalSize, expiryText, cleared,
  type Inventory, type StorageFilter, type StorageAction, type StorageItem, type StorageReport,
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
const tabs = { library: '空间清理', favorites: '收藏', bin: '回收站' };
const verbs = { trash: '移入回收站', restore: '还原', purge: '彻底删除', favorite: '收藏', unfavorite: '取消收藏' };
const query = reactive<StorageFilter>({
  tab: request.tab, kinds: request.kinds, scope: request.scope ? new Set(request.scope) : null,
  account: '', kind: '', minMiB: 0, age: 0, safe: false, order: request.tab === 'bin' ? 'expiry' : 'largest',
});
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
const bin = computed(() => query.tab === 'bin');
const inBin = computed(() => snapshot.value.items.filter(v => v.deletedAt));
const available = computed(() => snapshot.value.items.filter(v => !v.deletedAt));
const favorites = computed(() => available.value.filter(v => v.favorite));
const library = computed(() => new Map(account.matches.map(m => [recordKey(m), m])));
const protectedKeys = computed(() => new Set(account.matches.filter(protectedMatch).map(recordKey)));
const visible = computed(() => filterItems(snapshot.value.items, query, protectedKeys.value, now.value));
const shown = computed(() => visible.value.slice((page.value - 1) * pageSize, page.value * pageSize));
const pages = computed(() => Math.max(1, Math.ceil(visible.value.length / pageSize)));
const selectedItems = computed(() => visible.value.filter(v => selected.value.has(v.id) && !v.problem));
const removable = computed(() => selectedItems.value.filter(v => !v.favorite));
const kinds = computed(() => query.scope && request.kinds?.length ? request.kinds
  : [...new Set(snapshot.value.items.flatMap(i => i.refs.map(r => r.kind)).filter(Boolean))]);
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
  selected.value.clear();
  page.value = 1;
  if (list.value) list.value.scrollTop = 0;
}
watch(query, resetSelection, { flush: 'sync' });
watch(page, () => { if (list.value) list.value.scrollTop = 0; });
function changeTab(tab: StorageTab) {
  Object.assign(query, { tab, account: '', kind: '', minMiB: 0, age: 0, safe: false,
    scope: tab === 'library' && request.scope ? new Set(request.scope) : null,
    order: tab === 'bin' ? 'expiry' : 'largest' });
  resetSelection();
}
function toggleAll(invert = false) {
  selected.value = new Set(visible.value.filter(i => !i.problem && (!invert || !selected.value.has(i.id))).map(i => i.id));
}
function selectGame(item: StorageItem) {
  const game = refKey(item.refs[0]!);
  selected.value = new Set(visible.value.filter(i => !i.problem && i.refs.some(r => refKey(r) === game)).map(i => i.id));
}
function focusDialog() { void nextTick(() => dialog.value?.focus()); }
function review(action: StorageAction, items: StorageItem[]) {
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
      else review(request.intent === 'star' ? (item.favorite ? 'unfavorite' : 'favorite') : 'trash', [item]);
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
  if (busy.value || loading.value) return;
  if (preview.value) {
    preview.value = '';
    void invoke('storage_preview', { id: null }).catch(() => {});
  } else if (pending.value && !request.path) pending.value = null;
  else storage.request = null;
  focusDialog();
}
function escape(event: KeyboardEvent) {
  if (event.key === 'Escape' && ownsTopModalLayer('storage')) {
    event.stopPropagation();
    event.preventDefault();
    close();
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
      if (!busy.value && !loading.value && !pending.value && !preview.value) void refresh();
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
      <section ref="dialog" class="manager" :class="{ review: pending }" role="dialog" aria-modal="true"
        aria-labelledby="storage-title" tabindex="-1" @keydown.tab="onDialogTab">
        <header>
          <h2 id="storage-title">{{ preview ? '视频预览' : pending ? (pending.emptyAll ? '清空整个回收站' : verbs[pending.action]) : '视频管理' }}</h2>
          <span v-if="!pending && !preview" class="sub">本机文件 · {{ fmtBytes(sum) }}</span>
          <button type="button" class="close" :disabled="busy || loading" aria-label="关闭" @click="close">×</button>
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
            <p v-else>{{ pending.action === 'favorite' ? '收藏后，批量清理会跳过这些视频。' : '取消收藏后，这些视频将不再受收藏保护。' }}</p>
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
          <nav aria-label="视频管理">
            <button v-for="(title, key) in tabs" :key="key" :aria-pressed="query.tab === key"
              :disabled="loading" @click="changeTab(key)">{{ title }} <small>{{ count[key] }}</small></button>
            <button class="push" :disabled="loading" @click="refresh()">刷新</button>
          </nav>
          <div class="capacity">
            <div class="meter" aria-hidden="true"><b :style="{ width: sum ? (totalSize(available) / sum * 100) + '%' : '0%' }" /><i v-if="inBin.length" /></div>
            <span>资料库 {{ fmtBytes(totalSize(available)) }}</span>
            <span class="warn">回收站占用 {{ fmtBytes(totalSize(inBin)) }}</span>
            <span v-if="bin" class="push">到期后启动或运行时清理</span>
            <span v-else class="push">收藏受保护 · 新移入保留 {{ snapshot.days }} 天</span>
          </div>
          <div class="filters">
            <button v-if="query.scope" class="scope" title="解除对局和视频类型限制" @click="query.scope = null; query.kind = ''">
              {{ request.wholeMatch ? '本局' : '当前筛选 · ' + query.scope.size + ' 局' }} ×
            </button>
            <select v-model="query.account" aria-label="账户">
              <option value="">全部账户</option>
              <option v-for="[id, name] in account.accountLabels" :key="id" :value="id">{{ name }}</option>
            </select>
            <select v-model="query.kind" aria-label="视频类型">
              <option value="">{{ query.scope && request.kinds?.length ? request.kinds.join('、') : '全部类型' }}</option>
              <option v-for="kind in kinds" :key="kind">{{ kind }}</option>
            </select>
            <select v-model="query.age" aria-label="录像日期">
              <option :value="0">全部日期</option>
              <option v-for="age in [7, 30, 90, 180, 365]" :key="age" :value="age">{{ age }} 天前</option>
            </select>
            <select v-model="query.minMiB" aria-label="文件大小">
              <option :value="0">全部大小</option>
              <option v-for="size in [50, 100, 500, 1024]" :key="size" :value="size">≥ {{ size }} MB</option>
            </select>
            <select v-model="query.order" class="push" aria-label="排序">
              <option value="largest">最大优先</option>
              <option value="oldest">最早优先</option>
              <option value="newest">最新优先</option>
              <option v-if="bin" value="expiry">即将到期</option>
            </select>
          </div>
          <div class="toolbar">
            <button :disabled="loading" @click="toggleAll()">全选</button>
            <button :disabled="loading" @click="toggleAll(true)">反选</button>
            <button :disabled="!selected.size" @click="selected.clear()">取消选择</button>
            <label v-if="query.tab === 'library'"><input v-model="query.safe" type="checkbox"> 跳过 MVP、SVP 和三杀以上对局</label>
            <button v-if="bin" class="danger push" :disabled="!inBin.length || loading" @click="review('purge', inBin)">清空回收站</button>
            <span v-else class="sub push">{{ visible.length }} 个视频 · {{ fmtBytes(totalSize(visible)) }}</span>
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
              {{ bin && !inBin.length ? '回收站为空' : query.tab === 'favorites' && !favorites.length ? '还没有收藏视频' : '没有符合条件的视频' }}
            </p>
            <template v-else>
              <div v-for="item in shown" :key="item.id" class="clip" :class="{ checked: selected.has(item.id) }">
                <label>
                  <input v-model="selected" type="checkbox" :value="item.id" :disabled="!!item.problem" :aria-label="'选择 ' + item.name">
                  <span class="ident">
                    <span class="line"><strong>{{ item.refs[0]?.kind || '录像' }}</strong>
                      <span v-if="item.favorite" class="warn">已收藏</span>
                      <span v-if="item.refs.length > 1" class="warn">共用 × {{ item.refs.length }}</span>
                      <span class="name" :title="item.refs[0]?.path">{{ item.name || '未找到路径' }}</span>
                    </span>
                    <span class="sub">{{ label(item.refs[0]!) }}</span>
                  </span>
                </label>
                <span class="size">{{ fmtBytes(item.bytes) }}</span>
                <span v-if="item.problem" class="problem" :title="item.problem">{{ item.problem }}</span>
                <template v-else>
                  <span v-if="bin" class="warn" :title="'移入 ' + date(item.deletedAt) + ' · 到期 ' + date(item.expiresAt)">{{ expiryText(item.expiresAt, now) }}</span>
                  <button v-else @click="selectGame(item)">选本局</button>
                  <button @click="play(item)">预览</button>
                  <button v-if="bin" @click="review('restore', [item])">还原</button>
                  <button v-else @click="review(item.favorite ? 'unfavorite' : 'favorite', [item])">{{ item.favorite ? '取消收藏' : '收藏' }}</button>
                </template>
              </div>
            </template>
          </div>
          <footer>
            <span>已选 {{ selectedItems.length }} 个 · {{ fmtBytes(totalSize(selectedItems)) }}</span>
            <template v-if="pages > 1">
              <button :disabled="page === 1" @click="page--">上一页</button>{{ page }} / {{ pages }}
              <button :disabled="page === pages" @click="page++">下一页</button>
            </template>
            <template v-if="bin">
              <button class="push" :disabled="!selectedItems.length || loading" @click="review('restore', selectedItems)">还原所选</button>
              <button class="danger" :disabled="!selectedItems.length || loading" @click="review('purge', selectedItems)">彻底删除</button>
            </template>
            <template v-else>
              <button v-if="selectedItems.length && !removable.length" class="push" :disabled="loading" @click="review('unfavorite', selectedItems)">取消收藏</button>
              <button v-else class="push" :disabled="!removable.length || loading" @click="review('favorite', removable)">收藏所选</button>
              <button class="primary" :disabled="!removable.length || loading" @click="review('trash', removable)">移入回收站{{ removable.length ? ' · ' + removable.length : '' }}</button>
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
  width: min(970px, 95vw); height: min(790px, 92vh); display: flex; flex-direction: column;
  color: var(--ink); font: 13px var(--font-sans); background: var(--surface);
  border: 1px solid var(--border); border-radius: 10px; box-shadow: 0 24px 90px #0009;
  overflow: hidden; outline: none;
}
.review { width: min(570px, 94vw); height: auto; max-height: 85vh; }
header, nav, .filters, .toolbar, .capacity, footer, label, .line, .clip {
  display: flex; align-items: center; gap: 10px;
}
header, nav, .filters, .toolbar, .capacity, footer, .notice, .result { padding: 10px 20px; flex-shrink: 0; }
header { padding-top: 16px; }
h2 { font-size: 18px; font-weight: var(--w-bold); margin: 0; }
button, select {
  font: inherit; white-space: nowrap; color: var(--ink-2); cursor: pointer;
  padding: 6px 10px; border-radius: var(--radius); background: var(--surface-3); border: 1px solid transparent;
}
select { max-width: 150px; background: var(--surface-2); border-color: var(--border); }
button:hover:enabled, select:hover { color: var(--ink); border-color: var(--ink-4); }
button:disabled { opacity: .45; cursor: default; }
button:focus-visible, select:focus-visible, input:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; }
input { margin: 0; width: 15px; height: 15px; accent-color: var(--accent); }
label { cursor: pointer; }
.close { font-size: 22px; line-height: 1; background: none; }
.push, .close { margin-left: auto; }
.sub, .capacity, .toolbar, .name, .clip { font-size: 12px; color: var(--ink-2); }
.warn, .problem, summary { color: var(--warn); }
.danger { color: var(--accent-hi); }
.primary, .permanent { background: var(--accent); color: var(--accent-ink); font-weight: var(--w-semibold); }
.primary:hover:enabled, .permanent:hover:enabled { background: var(--accent-hi); }
nav { padding-block: 0; border-bottom: 1px solid var(--border); }
nav button, .clip button { background: transparent; }
nav button[aria-pressed="true"] { border-bottom: 2px solid var(--accent); border-radius: 0; color: var(--ink); font-weight: var(--w-semibold); }
small, .size { font-family: var(--font-mono); font-variant-numeric: tabular-nums; }
small { margin-left: 4px; color: var(--ink-2); }
.capacity, .filters, .toolbar, footer { flex-wrap: wrap; }
.capacity { padding-block: 16px; gap: 14px; }
.meter { height: 6px; border-radius: 4px; display: flex; overflow: hidden; width: 22%; background: var(--surface-3); }
.meter b { background: var(--ink-2); }
.meter i { background: var(--warn); flex: 1; }
.filters { padding-block: 0; gap: 6px; }
.scope { color: var(--ink); background: var(--accent-soft); }
.toolbar { gap: 6px; border-bottom: 1px solid var(--border); }
.toolbar label { margin-left: 10px; }
.rows, .file-list { flex: 1; min-height: 0; overflow: auto; background: var(--bg); }
.file-list { margin: 0; padding: 0 20px; list-style: none; flex: 0 1 auto; }
.file-list li { padding: 10px 0; line-height: 1.65; overflow-wrap: anywhere; user-select: text; }
.clip, li { border-bottom: 1px solid var(--border-soft); }
.clip { gap: 6px; padding: 9px 20px; }
.clip:hover { background: var(--surface-2); }
.clip.checked { background: color-mix(in oklch, var(--accent-soft) 45%, var(--surface)); }
.clip label { flex: 1; min-width: 0; gap: 14px; }
.clip input, strong, .warn { flex-shrink: 0; }
.ident { display: grid; min-width: 0; gap: 4px; }
.name, .ident .sub, .problem { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.problem { max-width: 220px; }
strong { color: var(--ink); font-size: 13px; font-weight: var(--w-semibold); }
.size { color: var(--ink); margin-right: 10px; }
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
