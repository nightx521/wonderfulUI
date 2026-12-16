import { defineStore } from 'pinia';
import { shallowRef, ref } from 'vue';
import type { MatchRecord } from '@wonderful-ui/parser';
import { invoke } from '../tauri-adapter.ts';
import {
  matchKey, matchMarkKey,
  type MatchFavoriteReport, type MatchMark, type MatchMarkEntry,
  type StorageTab, type StorageItem, type StorageReport,
} from '../utils/storage.ts';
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
  const matchMarks = shallowRef(new Map<string, MatchMark>());
  const editing = shallowRef<{ item: StorageItem; onSaved?: (note: string) => void } | null>(null);
  const editingMatch = shallowRef<MatchRecord | null>(null);
  const unfavoriteMatchPrompt = shallowRef<{ match: MatchRecord; starredCount: number } | null>(null);
  const changing = ref(false);
  const pendingStar = shallowRef<{ path: string; active: boolean } | null>(null);
  const undoBatch = shallowRef<{ ids: string[]; message: string } | null>(null);
  let deadline: ReturnType<typeof setTimeout> | undefined;
  let revision = 0;
  let matchRevision = 0;

  function open(value: StorageRequest) { if (!changing.value) request.value = value; }

  function matchMarkOf(m: MatchRecord): MatchMark | undefined {
    return matchMarks.value.get(matchMarkKey(m));
  }

  function applyMatchMark(entry: MatchMarkEntry) {
    matchRevision++;
    const next = new Map(matchMarks.value);
    const key = matchKey(entry.openid, entry.matchId);
    if (entry.favorite || entry.note) {
      next.set(key, { favorite: entry.favorite, note: entry.note });
    } else {
      next.delete(key);
    }
    matchMarks.value = next;
  }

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

  async function loadVideoMarks() {
    const current = ++revision;
    try {
      const videoResult = await invoke<Record<string, VideoMark>>('storage_marks');
      if (revision === current) marks.value = new Map(Object.entries(videoResult ?? {}));
    } catch {
      /* ignore silent background refresh */
    }
  }

  async function loadMarks() {
    const current = ++revision;
    const currentMatch = ++matchRevision;
    try {
      const [videoResult, matchResult] = await Promise.all([
        invoke<Record<string, VideoMark>>('storage_marks'),
        invoke<MatchMarkEntry[]>('storage_match_marks').catch(() => [] as MatchMarkEntry[]),
      ]);
      if (revision === current) {
        marks.value = new Map(Object.entries(videoResult ?? {}));
      }
      if (matchRevision === currentMatch) {
        const nextMatches = new Map<string, MatchMark>();
        if (Array.isArray(matchResult)) {
          for (const entry of matchResult) {
            if (entry && (entry.favorite || entry.note)) {
              nextMatches.set(matchKey(entry.openid, entry.matchId), {
                favorite: !!entry.favorite,
                note: entry.note || '',
              });
            }
          }
        }
        matchMarks.value = nextMatches;
      }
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
      if (action === 'note') {
        const item = await invoke<StorageItem>('storage_item_by_path', { path });
        updateMarks([item]);
        editingMatch.value = null;
        editing.value = { item };
        return;
      }
      const updated = await invoke<StorageItem>('storage_toggle_favorite', { path, favorite: desired });
      updateMarks([updated]);
    } catch (err) {
      const msg = typeof err === 'string' && err.trim() && !err.includes('\\') && !err.includes('/')
        ? err.trim()
        : '视频状态已变化，请刷新后重试。';
      useUiStore().showToast(msg, 'error');
    } finally { changing.value = false; pendingStar.value = null; }
  }

  function openMatchNote(match: MatchRecord) {
    if (changing.value) return;
    editing.value = null;
    editingMatch.value = match;
  }

  async function saveMatchNote(match: MatchRecord, note: string) {
    const entry = await invoke<MatchMarkEntry>('storage_match_note', {
      openid: match.openID,
      matchId: match.matches_id,
      note,
    });
    applyMatchMark(entry);
    return entry;
  }

  async function toggleMatchFavorite(match: MatchRecord, cascadeVideos?: boolean) {
    if (changing.value) return;
    const current = matchMarkOf(match);
    const desired = !current?.favorite;

    // 取消收藏对局时，若局内仍有已收藏视频且未明确选择处理方式，先弹出轻确认防止误伤单独珍藏的视频
    if (!desired && cascadeVideos === undefined) {
      const starredPaths = new Set(
        match.videos
          .filter(v => v.video_src && marks.value.get(v.video_src)?.favorite)
          .map(v => v.video_src),
      );
      if (starredPaths.size > 0) {
        unfavoriteMatchPrompt.value = { match, starredCount: starredPaths.size };
        return;
      }
    }

    unfavoriteMatchPrompt.value = null;
    changing.value = true;
    try {
      const cascade = desired ? true : Boolean(cascadeVideos);
      const report = await invoke<MatchFavoriteReport>('storage_match_favorite', {
        openid: match.openID,
        matchId: match.matches_id,
        favorite: desired,
        cascadeVideos: cascade,
      });
      applyMatchMark(report.mark);
      if (cascade && report.updatedPaths.length > 0) {
        const nextMarks = new Map(marks.value);
        for (const p of report.updatedPaths) {
          const prev = nextMarks.get(p);
          if (desired) {
            nextMarks.set(p, { favorite: true, note: prev?.note });
          } else if (prev?.note) {
            nextMarks.set(p, { favorite: false, note: prev.note });
          } else {
            nextMarks.delete(p);
          }
        }
        marks.value = nextMarks;
        void loadVideoMarks();
      }
      const ui = useUiStore();
      if (desired) {
        if (report.videosSkipped > 0) {
          ui.showToast(`已收藏对局及 ${report.videosUpdated} 个可用视频（跳过 ${report.videosSkipped} 个不可用视频）`);
        } else if (report.videosUpdated > 0) {
          ui.showToast(`已收藏对局并自动收藏局内 ${report.videosUpdated} 个视频`);
        } else {
          ui.showToast('已收藏对局');
        }
      } else if (cascade) {
        if (report.videosSkipped > 0) {
          ui.showToast(`已取消对局收藏及 ${report.videosUpdated} 个视频收藏（${report.videosSkipped} 个仍受其他已收藏对局保护）`);
        } else {
          ui.showToast(`已取消对局收藏及局内 ${report.videosUpdated} 个视频收藏`);
        }
      } else {
        ui.showToast('已取消对局收藏');
      }
    } catch (err) {
      const msg = typeof err === 'string' && err.trim() && !err.includes('\\') && !err.includes('/')
        ? err.trim()
        : '对局收藏操作失败，请刷新后重试。';
      useUiStore().showToast(msg, 'error');
    } finally {
      changing.value = false;
    }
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

  return {
    request, open, showCleared, marks, matchMarks, matchMarkOf, updateMarks, loadMarks,
    editing, editingMatch, unfavoriteMatchPrompt, changing, pendingStar,
    homeAction, openMatchNote, saveMatchNote, toggleMatchFavorite,
    undoBatch, offerUndo, undo,
  };
});
