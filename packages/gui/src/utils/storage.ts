import type { MatchRecord } from '@wonderful-ui/parser';
import { matchAchievementCategory } from './match-metadata.ts';

export type StorageAction = 'trash' | 'restore' | 'purge' | 'favorite' | 'unfavorite';
export type StorageTab = 'library' | 'favorites' | 'bin';
export interface VideoRef {
  account: string;
  matchId: string;
  videoId: string;
  path: string;
  kind: string;
  time: number;
  map: string;
}
export interface StorageItem {
  id: string;
  name: string;
  bytes: number;
  refs: VideoRef[];
  favorite: boolean;
  problem: string | null;
  deletedAt: number;
  expiresAt: number;
}
export interface Inventory { items: StorageItem[]; days: number }
export interface StorageReport { done: number; bytes: number; failures: string[]; cancelled: boolean }
export const DAY = 86_400_000;
export const matchKey = (owner: string, game: string) => JSON.stringify([owner, game]);
export const refKey = (v: VideoRef) => matchKey(v.account, v.matchId);
export const recordKey = (m: MatchRecord) => matchKey(m.openID, m.matches_id);
export const cleared = (m: MatchRecord) => (m as MatchRecord & { wui_cleared?: boolean }).wui_cleared === true;
export const totalSize = (items: StorageItem[]) => items.reduce((n, item) => n + item.bytes, 0);

export function protectedMatch(m: MatchRecord) {
  return matchAchievementCategory(m) !== 'other'
    || m.videos.some(v => ['三杀时刻', '四杀时刻', '五杀时刻'].includes(v.video_type));
}

export function expiryText(at: number, now: number) {
  const left = at - now;
  if (left <= 0) return '已到期 · 等待清理';
  if (left < DAY) return '剩 ' + Math.ceil(left / 3600000) + ' 小时';
  return '剩 ' + Math.ceil(left / DAY) + ' 天';
}

export interface StorageFilter {
  tab: StorageTab;
  scope: Set<string> | null;
  kinds?: string[];
  account: string;
  kind: string;
  age: number;
  minMiB: number;
  safe: boolean;
  order: 'newest' | 'oldest' | 'largest' | 'expiry';
}

export function filterItems(items: StorageItem[], filter: StorageFilter, protectedKeys: Set<string>, now: number) {
  const { tab, scope, account, kind, age, minMiB, safe, order } = filter;
  return items.filter(item => {
    if (!!item.deletedAt !== (tab === 'bin') || (tab === 'favorites' && !item.favorite)) return false;
    if (item.bytes < minMiB * 1024 * 1024) return false;
    // A single shared file can affect more than one account or highlight.
    // Never include it in a narrowed cleanup if ANY reference falls outside the filters.
    return item.refs.length > 0 && item.refs.every(r =>
      (!account || r.account === account) && (!kind || r.kind === kind)
      && (!age || (r.time > 0 && r.time <= now - age * DAY))
      && (!scope || (scope.has(refKey(r)) && (!filter.kinds?.length || filter.kinds.includes(r.kind))))
      && (!safe || !protectedKeys.has(refKey(r))));
  }).sort((a, b) => {
    if (order === 'largest') return b.bytes - a.bytes;
    if (order === 'expiry') return a.expiresAt - b.expiresAt;
    return ((a.deletedAt || a.refs[0]!.time) - (b.deletedAt || b.refs[0]!.time)) * (order === 'oldest' ? 1 : -1);
  });
}
