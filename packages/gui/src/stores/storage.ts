import { defineStore } from 'pinia';
import { shallowRef, ref } from 'vue';
import { invoke } from '../tauri-adapter.ts';
import type { StorageTab, Inventory, StorageItem, StorageReport } from '../utils/storage.ts';
import { useAccountStore } from './account.ts';
import { useUiStore } from './ui.ts';

interface VideoMark { favorite: boolean; note?: string }

export interface StorageRequest {
  tab: StorageTab;
  scope?: string[];
  kinds?: string[];
  paths?: Set<string>;
  path?: string;
  intent?: 'trash';
  wholeMatch?: boolean;
}

export const useStorageStore = defineStore('storage', () => {
  const request = shallowRef<StorageRequest | null>(null);
  const showCleared = ref(false);
  const marks = shallowRef(new Map<string, VideoMark>());
  const editing = shallowRef<{ item: StorageItem; onSaved?: (note: string) => void } | null>(null);
  const changing = ref(false);
  const pendingStar = shallowRef<{ path: string; active: boolean } | null>(null);
  const undoBatch = shallowRef<{ ids: string[]; message: string } | null>(null);
  let deadline: ReturnType<typeof setTimeout> | undefined;
  let revision = 0;

  function open(value: StorageRequest) { if (!changing.value) request.value = value; }

  function updateMarks(items: StorageItem[], replace = false) {
    revision++;
    const next = replace ? new Map<string, VideoMark>() : new Map(marks.value);
    for (const item of items) {
      if (item.deletedAt) continue;
      for (const r of item.refs) {
        if (!r.path) continue;
        if (item.favorite || item.note) next.set(r.path, { favorite: item.favorite, note: item.note });
        else next.delete(r.path);
      }
    }
    marks.value = next;
  }

  async function loadMarks() {
    const current = ++revision;
    try {
      const result = await invoke<Record<string, VideoMark>>('storage_marks');
      if (revision === current) marks.value = new Map(Object.entries(result));
    } catch {
      if (revision === current) useUiStore().showToast('收藏和备注读取失败，请打开视频管理刷新。', 'error');
    }
  }

  async function homeAction(path: string, action: 'star' | 'note') {
    if (!path || changing.value) return;
    changing.value = true;
    const desired = !marks.value.get(path)?.favorite;
    if (action === 'star') pendingStar.value = { path, active: desired };
    try {
      const result = await invoke<Inventory>('storage_inventory');
      updateMarks(result.items, true);
      const item = result.items.find(i => !i.deletedAt && i.refs.some(r => r.path === path));
      if (!item) throw new Error();
      if (action === 'note') {
        editing.value = { item };
        return;
      }
      if (item.problem) throw new Error();
      if (item.favorite === desired) return;
      const report = await invoke<StorageReport>('storage_apply', {
        action: desired ? 'favorite' : 'unfavorite', ids: [item.id],
      });
      if (!report.done) throw new Error();
      updateMarks([{ ...item, favorite: desired }]);
    } catch {
      useUiStore().showToast('视频状态已变化，请刷新后重试。', 'error');
    } finally { changing.value = false; pendingStar.value = null; }
  }

  function offerUndo(ids: string[], message: string) {
    clearTimeout(deadline);
    undoBatch.value = ids.length ? { ids, message } : null;
    if (ids.length) deadline = setTimeout(() => { undoBatch.value = null; }, 8000);
  }

  async function undo() {
    const batch = undoBatch.value;
    if (!batch || changing.value) return '';
    changing.value = true;
    offerUndo([], '');
    let message = '';
    try {
      const result = await invoke<StorageReport>('storage_apply', { action: 'restore', ids: batch.ids });
      message = '已还原 ' + result.done + ' 个视频' + (result.failures.length ? '，未还原 ' + result.failures.length + ' 个，请检查回收站' : '');
      await useAccountStore().loadLibrary();
    } catch { message = '未能完成撤销，请刷新并核对回收站。'; }
    finally { changing.value = false; }
    if (!request.value) useUiStore().showToast(message);
    return message;
  }

  return { request, open, showCleared, marks, updateMarks, loadMarks, editing, changing, pendingStar, homeAction,
    undoBatch, offerUndo, undo };
});
