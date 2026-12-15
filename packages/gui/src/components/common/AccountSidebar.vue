<template>
  <aside class="pane accounts" aria-label="账户列表">
    <div class="pane-head">
      <span class="pane-title">账户</span>
      <span class="pane-sub">{{ realCount }} 个</span>
    </div>
    <div v-if="realCount === 0" class="empty">
      <div class="empty-title">还没有账户数据</div>
    </div>
    <div v-else class="account-list" role="listbox" aria-label="账户">
      <div
        v-if="allRow.some(a => a.openid === ALL_ACCOUNTS)"
        class="account is-all"
        :class="rowClass(allRow.find(a => a.openid === ALL_ACCOUNTS)!)"
        role="option"
        :aria-selected="account.selectedAccountId === ALL_ACCOUNTS"
        :tabindex="rowTabIndex(ALL_ACCOUNTS)"
        :data-account-id="ALL_ACCOUNTS"
        :data-tip="rowTip(allRow.find(a => a.openid === ALL_ACCOUNTS)!)"
        @click="onSelect(ALL_ACCOUNTS)"
        @keydown="onAccountKeydown($event, ALL_ACCOUNTS)"
      >
        <span class="account-main">
          <span class="account-name">全部</span>
        </span>
        <span class="account-count">{{ countText(allRow.find(a => a.openid === ALL_ACCOUNTS)!) }}</span>
      </div>
      <div class="account-sortable-list" role="presentation">
        <div v-for="a in allRow.filter(x => x.openid !== ALL_ACCOUNTS)" :key="a.openid"
        class="account"
        :class="rowClass(a)"
        role="option"
        :aria-selected="a.openid === account.selectedAccountId"
        :tabindex="rowTabIndex(a.openid)"
        :data-account-id="a.openid"
        :data-tip="rowTip(a)"
        :aria-description="formerNamesText(a) || undefined"
        @click="onSelect(a.openid)"
        @keydown="onAccountKeydown($event, a.openid)"
      >
        <span class="account-main">
          <span v-if="a.openid !== ALL_ACCOUNTS" class="account-grip" aria-hidden="true">
            <WIcon icon="ph:dots-six-vertical" :size="13" />
          </span>
          <input
            v-if="editingOpenid === a.openid"
            :ref="setRenameInputRef"
            class="account-rename-input"
            type="text"
            v-model="renameValue"
            placeholder="昵称#编号"
            aria-label="账户显示名"
            @blur="onInputBlur($event, a)"
            @keydown.enter="($event.target as HTMLInputElement).blur()"
            @keydown.escape.stop="cancelRename()"
          />
          <span v-else class="account-name">{{ a.openid === ALL_ACCOUNTS ? '全部' : accountLabel(a) }}</span>
        </span>
        <button
          v-if="a.openid !== ALL_ACCOUNTS"
          class="account-edit-btn"
          type="button"
          :aria-label="editingOpenid === a.openid ? '保存' : '重命名账户'"
          :data-action="'rename-account'"
          :data-account-id="a.openid"
          @click.stop="editingOpenid === a.openid ? commitRename(a) : startRename(a)"
        >
          <WIcon :icon="editingOpenid === a.openid ? 'ph:check' : 'ph:pencil-simple'" :size="12" />
        </button>
        <span class="account-count">{{ countText(a) }}</span>
        <button v-if="a.error && a.errorCode === 'partial_records'" type="button" class="account-warning-btn"
          aria-label="处理已跳过的异常记录" :data-tip="warningTip(a)" @click.stop="openWarning($event,a)">!</button>
      </div>
      </div>
    </div>
    <div class="pane-foot storage-links">
      <button type="button" class="pane-foot-item" @click="storage.open({ tab: 'library' })"><WIcon icon="ph:film-strip" :size="15" />视频管理</button>
      <button type="button" class="pane-foot-item" @click="storage.open({ tab: 'bin' })"><WIcon icon="ph:trash" :size="15" />回收站</button>
    </div>
    <div class="pane-foot">
      <button
        class="pane-foot-item pane-foot-item--gear"
        type="button"
        aria-label="设置"
        data-tip="设置"
        @click="onSettingsClick"
      >
        <WIcon icon="ph:gear" :size="14" />
        <span>设置</span>
        <span v-if="update.badge" class="pane-foot-badge" aria-hidden="true" />
      </button>
      <button
        class="pane-foot-version"
        type="button"
        :aria-label="`当前版本 v${APP_VERSION}`"
        data-tip="关于 WonderfulUI"
        @click="onVersionClick"
      >
        v{{ APP_VERSION }}
      </button>
    </div>
  </aside>
  <RecordWarningConfirm v-if="warning" :key="warning.openid" v-bind="warning" @close="warning=null" />
</template>

<script setup lang="ts">
import {
  ref,
  computed,
  watch,
  onMounted,
  onUnmounted,
  nextTick,
  type ComponentPublicInstance,
} from 'vue';
import WIcon from './WIcon.vue';
import RecordWarningConfirm from './RecordWarningConfirm.vue';
import Sortable from 'sortablejs';
import { useAccountStore, ALL_ACCOUNTS, type Account } from '../../stores/account.ts';
import { useFilterStore } from '../../stores/filter.ts';
import { useSettingsStore } from '../../stores/settings.ts';
import { useUiStore } from '../../stores/ui.ts';
import { APP_VERSION } from '../../utils/version.ts';
import { useUpdateStore } from '../../stores/update.ts';
import { accountReadFeedback } from '../../utils/account-status.ts';

import { cleared } from '../../utils/storage.ts';
import { useStorageStore } from '../../stores/storage.ts';
const storage = useStorageStore();
const account = useAccountStore();
const filterStore = useFilterStore();
const settings = useSettingsStore();
const ui = useUiStore();
const update = useUpdateStore();
const warning=ref<{openid:string;expected:string;label:string;position:{x:number;y:number}}|null>(null);
function openWarning(event:MouseEvent,a:Account){
  const rect=(event.currentTarget as HTMLElement).getBoundingClientRect();
  warning.value={openid:a.openid,expected:a.error!,label:accountLabel(a),position:{x:Math.max(16,Math.min(rect.right+8,window.innerWidth-326)),y:Math.max(16,Math.min(rect.top,window.innerHeight-270))}};
}

function onSettingsClick() {
  settings.setOpen(true);
}

function onVersionClick() {
  if (update.badge && update.update) {
    update.openModal();
    return;
  }
  settings.setTab('about');
  settings.setOpen(true);
  void update.checkForUpdate(false);
}

const editingOpenid = ref<string | null>(null);
const renameValue = ref('');
const renameInputRef = ref<HTMLInputElement | null>(null);
let sortable: Sortable | null = null;

function setRenameInputRef(element: Element | ComponentPublicInstance | null) {
  renameInputRef.value = element instanceof HTMLInputElement ? element : null;
}

const realCount = computed(() =>
  account.realAccounts.length
);

const displayed = computed(() => storage.showCleared ? account.matches : account.matches.filter(m => !cleared(m)));
const hiddenCounts = computed(() => {
  const counts = new Map<string, number>();
  if (!storage.showCleared) for (const m of account.matches) {
    if (cleared(m)) counts.set(m.openID, (counts.get(m.openID) ?? 0) + 1);
  }
  return counts;
});
function visibleTotal(a: Account) { return Math.max(0, a.matchCount - (hiddenCounts.value.get(a.openid) ?? 0)); }

const filteredCounts = computed(() =>
  filterStore.filteredAccountCounts(displayed.value, account.realAccounts)
);

const hasActiveFilters = computed(() => filterStore.activeCount > 0);

const allRow = computed(() => account.accountsForRender);

function accountLabel(a: Account): string {
  return account.accountLabels.get(a.openid) ?? a.openid;
}

function filteredCount(a: Account): number {
  if (!hasActiveFilters.value) return a.openid === ALL_ACCOUNTS
    ? displayed.value.length
    : visibleTotal(a);
  // filteredAccountCounts intentionally omits zero-hit real accounts.
  return filteredCounts.value.get(a.openid) ?? 0;
}

function countText(a: Account): string {
  if (a.openid === ALL_ACCOUNTS) {
    return hasActiveFilters.value
      ? `${filteredCount(a)} / ${displayed.value.length}`
      : `${displayed.value.length}`;
  }
  if (a.error && a.errorCode !== 'partial_records') return '!';
  const count = hasActiveFilters.value ? `${filteredCount(a)} / ${visibleTotal(a)}` : `${visibleTotal(a)}`;
  return count;
}

function rowTip(a: Account): string {
  if (a.openid === ALL_ACCOUNTS) {
    return hasActiveFilters.value
      ? `所有账户的高光\n${filteredCount(a)} / ${displayed.value.length} 条命中`
      : `所有账户的高光\n${displayed.value.length} 条高光`;
  }
  const formerNames = formerNamesText(a);
  const detail = warningTip(a) || (visibleTotal(a) === 0
    ? '暂无高光'
    : hasActiveFilters.value ? `${countText(a)} 条命中` : `${visibleTotal(a)} 条高光`);
  return [accountLabel(a), formerNames, detail].filter(Boolean).join('\n');
}

function formerNamesText(a: Account): string {
  return a.formerNames?.length ? `曾用名：${a.formerNames.join('、')}` : '';
}

function warningTip(a: Account): string {
  const failure = accountReadFeedback(a);
  return failure ? `${failure.title}\n${failure.cause}\n${failure.action}` : '';
}

function rowClass(a: Account): Record<string, boolean> {
  return {
    'is-selected': a.openid === account.selectedAccountId,
    'is-error': !!a.error && a.errorCode !== 'partial_records',
    'is-warning': !!a.error && a.errorCode === 'partial_records',
    'is-all': a.openid === ALL_ACCOUNTS,
    'is-editing': editingOpenid.value === a.openid,
    'is-filter-empty': hasActiveFilters.value && filteredCount(a) === 0 && a.openid !== account.selectedAccountId,
  };
}

function onSelect(openid: string) {
  if (editingOpenid.value) return;
  account.selectAccount(openid);
}

function rowTabIndex(openid: string): 0 | -1 {
  const selected = account.selectedAccountId;
  if (selected) return selected === openid ? 0 : -1;
  return allRow.value[0]?.openid === openid ? 0 : -1;
}

function onAccountKeydown(event: KeyboardEvent, openid: string) {
  if (event.target !== event.currentTarget || editingOpenid.value) return;
  if (event.key === 'Enter' || event.key === ' ') {
    event.preventDefault();
    onSelect(openid);
    return;
  }
  if (!['ArrowUp', 'ArrowDown', 'Home', 'End'].includes(event.key)) return;
  const rows = Array.from(
    document.querySelectorAll<HTMLElement>('.pane.accounts .account[role="option"]'),
  );
  const current = rows.indexOf(event.currentTarget as HTMLElement);
  if (current < 0 || rows.length === 0) return;
  event.preventDefault();
  let next = current;
  if (event.key === 'ArrowUp') next = Math.max(0, current - 1);
  else if (event.key === 'ArrowDown') next = Math.min(rows.length - 1, current + 1);
  else if (event.key === 'Home') next = 0;
  else if (event.key === 'End') next = rows.length - 1;
  rows[next]?.focus({ preventScroll: true });
}

function startRename(a: Account) {
  editingOpenid.value = a.openid;
  renameValue.value = a.customName ?? '';
  nextTick(() => {
    renameInputRef.value?.focus();
    renameInputRef.value?.select();
  });
}

function onInputBlur(e: FocusEvent, a: Account) {
  // When the blur is because the user clicked the save (✓) button,
  // skip the blur-save — the button's @click handler will commit.
  // Otherwise we get a double-commit race: blur's async commitRename
  // clears editingOpenid before the click handler runs, which makes
  // the click evaluate to a startRename call that re-enters edit mode.
  const related = e.relatedTarget as HTMLElement | null;
  if (related?.closest('.account-edit-btn')) return;
  void commitRename(a);
}

function cancelRename() {
  editingOpenid.value = null;
  renameValue.value = '';
}

async function commitRename(a: Account) {
  // Guard against re-entry: Enter calls .blur() which also fires
  // commitRename; we must not run twice for one save action.
  if (a.openid !== editingOpenid.value) return;
  const val = renameValue.value.trim();
  try {
    await account.renameAccount(a.openid, val || null);
  } catch (e) {
    // Keep the input open so the user can fix the value. Surface the error
    // instead of silently swallowing it.
    ui.showToast(`重命名失败: ${(e as Error)?.message ?? String(e)}`, 'error');
    return;
  }
  // Only clear editing state if the user is still on this row. They may
  // have hit Esc and started editing a different account meanwhile.
  if (editingOpenid.value === a.openid) editingOpenid.value = null;
  renameValue.value = '';
}

function initSortable() {
  if (sortable) return;
  const list = document.querySelector<HTMLElement>(`.pane.accounts ${sortableListSelector}`);
  if (!list) return;
  sortable = new Sortable(list, {
    draggable: '.account:not(.is-all):not(.is-editing)',
    handle: '.account-grip',
    animation: 150,
    easing: 'cubic-bezier(0.16, 1, 0.3, 1)',
    direction: 'vertical',
    ghostClass: 'account-sortable-ghost',
    chosenClass: 'account-sortable-chosen',
    dragClass: 'account-sortable-drag',
    fallbackClass: 'account-sortable-fallback',
    forceFallback: true,
    fallbackOnBody: true,
    onStart: () => {
      document.querySelector('.pane.accounts')?.classList.add('is-account-sorting');
    },
    onEnd: () => {
      document.querySelector('.pane.accounts')?.classList.remove('is-account-sorting');
      requestAnimationFrame(() => {
        const el = document.querySelector<HTMLElement>(`.pane.accounts ${sortableListSelector}`);
        if (!el) return;
        const order = Array.from(el.querySelectorAll<HTMLElement>('.account[data-account-id]'))
          .map(el => el.dataset.accountId!)
          .filter(id => id !== ALL_ACCOUNTS);
        if (order.length > 0) {
          sortable?.destroy();
          sortable = null;
          account.saveAccountOrder(order).then(() => {
            nextTick(() => initSortable());
          }).catch(() => { nextTick(() => initSortable()); });
        }
      });
    },
  });
}

const sortableListSelector = '.account-sortable-list';

watch(() => realCount.value > 0, (hasAccounts) => {
  if (hasAccounts) {
    nextTick(() => initSortable());
  } else {
    sortable?.destroy();
    sortable = null;
  }
});

onMounted(() => {
  nextTick(() => initSortable());
});

onUnmounted(() => {
  sortable?.destroy();
  sortable = null;
});
</script>

<style scoped>
.account-warning-btn { flex-shrink:0;min-width:22px;height:24px;padding:0 5px;color:var(--warn);font-weight:var(--w-semibold);border-radius:var(--radius-sm);cursor:pointer; }
.account-warning-btn:hover { background:var(--surface-3); }
.account-list {
  list-style: none; padding: 6px 0; margin: 0;
  overflow-y: auto; flex: 1;
  min-height: 0;
}
.account-sortable-list {
  min-height: 0;
}
.account {
  display: flex; align-items: center; justify-content: space-between;
  gap: 6px;
  padding: 8px var(--pad);
  border-left: 2px solid transparent;
  cursor: pointer;
  transition: background 80ms ease-out, border-color 80ms ease-out, opacity 80ms ease-out;
}
.account:hover { background: var(--surface-2); }
.account.is-selected {
  background: var(--surface-2);
  border-left-color: var(--accent);
}
.account-main {
  display: flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
  flex: 1;
}
.account-grip {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 18px;
  height: 18px;
  margin-left: -9px;
  margin-right: 1px;
  color: var(--ink-4);
  cursor: grab;
  flex: 0 0 auto;
  touch-action: none;
  user-select: none;
}
.account-sortable-chosen .account-grip,
.account-sortable-drag .account-grip,
.account:active .account-grip { cursor: grabbing; }
.account-name { font-family: var(--font-sans); font-size: 13px; color: var(--ink); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.account-edit-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 22px;
  height: 22px;
  border-radius: 4px;
  color: var(--ink-3);
  opacity: 0;
  flex: 0 0 auto;
  transition: opacity 80ms ease-out, background 80ms ease-out, color 80ms ease-out;
}
.account:hover .account-edit-btn,
.account.is-editing .account-edit-btn,
.account-edit-btn:focus-visible {
  opacity: 1;
}
.account-edit-btn:hover {
  background: var(--surface-3);
  color: var(--ink);
}
.account-rename-input {
  width: 100%;
  min-width: 0;
  height: 24px;
  padding: 2px 6px;
  border-radius: 4px;
  border: 1px solid var(--border);
  background: var(--bg);
  color: var(--ink);
  font-family: var(--font-sans);
  font-size: 13px;
}
.account-rename-input:focus {
  border-color: var(--accent);
  outline: none;
}
.account-sortable-chosen {
  position: relative;
  z-index: 1;
  background: var(--surface-2);
  border-left-color: var(--accent);
}
.account-sortable-ghost {
  opacity: 0.36;
  background: var(--surface-3);
  border-left-color: var(--accent);
}
.account-sortable-ghost .account-main,
.account-sortable-ghost .account-count,
.account-sortable-ghost .account-edit-btn {
  opacity: 0.42;
}
.account-sortable-drag {
  box-sizing: border-box;
  background: var(--surface-3);
  border-left-color: var(--accent);
  opacity: 0.98;
  cursor: grabbing;
}
.account-sortable-fallback {
  box-sizing: border-box;
  background: var(--surface-3);
  border-left-color: var(--accent);
  opacity: 0.98;
  cursor: grabbing;
  pointer-events: none;
}
.accounts.is-account-sorting .account {
  transition:
    background 80ms ease-out,
    border-color 80ms ease-out,
    opacity 80ms ease-out,
    transform 150ms cubic-bezier(0.16, 1, 0.3, 1);
}
.account-count {
  color: var(--ink-3);
  font-size: 12px;
  font-family: var(--font-mono);
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
  margin-left: 8px;
}
.account.is-error .account-name { color: var(--ink-3); text-decoration: line-through; }
.account.is-error .account-count { color: var(--warn); }
.account.is-warning .account-count { color: var(--warn); }
.account.is-filter-empty:not(.is-selected) .account-name {
  color: var(--ink-3);
}
.account.is-filter-empty:not(.is-selected) .account-count {
  color: var(--ink-4);
}
.account.is-all {
  border-bottom: 1px solid var(--border-soft);
  margin-bottom: 2px;
  cursor: pointer;
}
.account.is-all .account-name { font-weight: var(--w-semibold); }
.account.is-all .account-main { gap: 0; }

.pane-foot {
  display: flex; align-items: center; justify-content: space-between;
  height: 40px;
  padding: 0 var(--pad);
  border-top: 1px solid var(--border-soft);
  background: var(--surface);
  flex-shrink: 0;
}
.pane-foot-item {
  display: inline-flex; align-items: center; gap: 5px;
  color: var(--ink-3);
  font-family: var(--font-sans);
  font-size: 12px;
  border-radius: var(--radius);
  padding: 4px 7px;
  transition: color 80ms ease-out, background 80ms ease-out;
}
.pane-foot-item:hover {
  color: var(--ink);
  background: var(--surface-2);
}
.storage-links .pane-foot-item { color: var(--ink-2); }
.pane-foot-item--gear { position: relative; }
.pane-foot-badge {
  position: absolute;
  top: 0;
  right: 0;
  width: 8px;
  height: 8px;
  border-radius: 50%;
  background: var(--accent);
  border: 2px solid var(--surface);
  pointer-events: none;
}
.pane-foot-version {
  color: var(--ink-4);
  font-family: var(--font-sans);
  font-size: 12px;
  border: 0;
  background: transparent;
  padding: 4px 6px;
  border-radius: var(--radius);
  cursor: pointer;
  transition: color 80ms ease-out, background 80ms ease-out;
}
.pane-foot-version:hover {
  color: var(--ink-2);
  background: var(--surface-2);
}
</style>
