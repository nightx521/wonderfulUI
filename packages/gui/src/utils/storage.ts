import { agentCn, mapCn } from './filters.ts';
import { resolveMatchResult } from './match-result.ts';
import type { MatchRecord } from '@wonderful-ui/parser';
import { matchAchievementCategory } from './match-metadata.ts';

export type StorageAction = 'trash' | 'restore' | 'purge' | 'favorite' | 'unfavorite';
export type StorageTab = 'library' | 'favorites' | 'duplicates' | 'bin';
export interface VideoRef {
  account: string;
  matchId: string;
  videoId: string;
  path: string;
  kind: string;
  time: number;
  durationMs?: number;
  map: string;
}
export interface StorageItem {
  id: string;
  name: string;
  bytes: number;
  refs: VideoRef[];
  favorite: boolean;
  note?: string;
  problem: string | null;
  deletedAt: number;
  expiresAt: number;
}
export interface Inventory { items: StorageItem[]; days: number }
export interface StorageReport { movedIds?: string[]; done: number; bytes: number; failures: string[]; cancelled: boolean }
export interface DupProgress { phase: 'size' | 'sample' | 'hash'; done: number; total: number }
export interface DuplicateGroup { hash: string; bytes: number; reclaimableBytes: number; items: StorageItem[] }
export interface DuplicateScanReport {
  groups: DuplicateGroup[];
  scannedFiles: number;
  hashedFiles: number;
  skippedFiles: number;
  duplicateFiles: number;
  reclaimableBytes: number;
  cancelled: boolean;
}
export const DAY = 86_400_000;
export const matchKey = (owner: string, game: string) => JSON.stringify([owner, game]);
export const refKey = (v: VideoRef) => matchKey(v.account, v.matchId);
export const recordKey = (m: MatchRecord) => matchKey(m.openID, m.matches_id);
export function sourceMatchId(m: MatchRecord): string {
  const src = (m as MatchRecord & { source_match_id?: string }).source_match_id;
  return m.matches_id.startsWith('history:') && src ? src : m.matches_id;
}
export const matchMarkKey = (m: MatchRecord) => matchKey(m.openID, sourceMatchId(m));
export interface MatchMark { favorite: boolean; note: string }
export interface MatchMarkEntry { openid: string; matchId: string; favorite: boolean; note: string }
export interface MatchFavoriteReport {
  mark: MatchMarkEntry;
  videosUpdated: number;
  videosSkipped: number;
  updatedPaths: string[];
}
export const cleared = (m: MatchRecord) => (m as MatchRecord & { wui_cleared?: boolean }).wui_cleared === true;
export const totalSize = (items: StorageItem[]) => items.reduce((n, item) => n + item.bytes, 0);

export function expiryText(at: number, now: number) {
  const left = at - now;
  if (left <= 0) return '已到期 · 等待清理';
  if (left < DAY) return '剩 ' + Math.ceil(left / 3600000) + ' 小时';
  return '剩 ' + Math.ceil(left / DAY) + ' 天';
}

export const facets = {
  account: '账户', kind: '视频类型', map: '地图', hero: '英雄', result: '胜负', achievement: '成就',
};
export const ranges = { date: '日期', size: '大小', duration: '时长' };
export const sortLabels = { largest: '最大优先', smallest: '最小优先', newest: '最新优先', oldest: '最早优先', expiry: '即将到期' };
export type Facet = keyof typeof facets;
export type RangeKey = keyof typeof ranges;
export type Order = keyof typeof sortLabels;
export type Bounds = [number | null, number | null];
export type StorageFilter = Record<Facet, string[]> & Record<RangeKey, Bounds>;
export const facetKeys = Object.keys(facets) as Facet[];
export const rangeKeys = Object.keys(ranges) as RangeKey[];
export function emptyFilter(): StorageFilter {
  return {
    account: [], kind: [], map: [], hero: [], result: [], achievement: [],
    date: [null, null], size: [null, null], duration: [null, null],
  };
}

type Facts = Record<Facet, string> & { time: number; duration: number };
export interface StorageRow {
  item: StorageItem;
  facts: Facts[];
  poster: string;
}

export function storageRows(items: StorageItem[], matches: Map<string, MatchRecord>): StorageRow[] {
  return items.filter(i => i.refs.length).map(item => {
    let poster = '';
    const facts = item.refs.map(r => {
      const match = matches.get(refKey(r));
      const video = match?.videos.find(v => v.video_id === r.videoId && v.video_src === r.path);
      if (!item.deletedAt && video?.video_poster) poster ||= video.video_poster;
      return {
        account: r.account, kind: r.kind || '未分类', time: r.time,
        duration: r.durationMs || video?.video_duration || 0,
        map: (match && mapCn(match)) || r.map || '未知地图',
        hero: (match && agentCn(match)) || '未知英雄',
        result: match ? resolveMatchResult(match).outcome : 'unknown',
        achievement: match ? matchAchievementCategory(match) : 'other',
      };
    });
    return { item, facts, poster };
  });
}

const labels: Partial<Record<Facet, Record<string, string>>> = {
  result: { win: '胜利', loss: '失败', draw: '平局', unknown: '未知' },
  achievement: { mvp: 'MVP', svp: 'SVP', other: '其他' },
};
export function optionLabel(key: Facet, value: string, accounts: Map<string, string>) {
  return key === 'account' ? accounts.get(value) || '历史账户' : labels[key]?.[value] ?? value;
}

export function inScope(item: StorageItem, scope: Set<string> | null, kinds?: string[]) {
  return !scope || item.refs.every(r => scope.has(refKey(r)) && (!kinds?.length || kinds.includes(r.kind)));
}

function within(value: number, [min, max]: Bounds, known = true) {
  if (min === null && max === null) return true;
  return known && (min === null || value >= min) && (max === null || value <= max);
}

// Each physical file must qualify across all its references. A facet count
// ignores that facet alone, so selecting one value never hides its siblings.
export function filterItems(rows: StorageRow[], filters: StorageFilter, ignore?: Facet) {
  const active = facetKeys.filter(k => k !== ignore && filters[k].length > 0);
  return rows.filter(({ item, facts }) =>
    within(item.bytes / 1024 ** 2, filters.size, item.bytes > 0)
    && facts.every(f => within(f.time, filters.date, f.time > 0)
      && within(f.duration / 1000, filters.duration, f.duration > 0)
      && active.every(k => filters[k].includes(f[k]))));
}

export function facetOptions(rows: StorageRow[], filters: StorageFilter, key: Facet, accounts: Map<string, string>) {
  const counts = new Map<string, number>();
  for (const v of filters[key]) counts.set(v, 0);
  for (const row of filterItems(rows, filters, key)) {
    for (const value of new Set(row.facts.map(f => f[key]))) {
      counts.set(value, (counts.get(value) ?? 0) + 1);
    }
  }
  const order = Object.keys(labels[key] ?? {});
  return [...counts].map(([value, count]) => ({ value, count, label: optionLabel(key, value, accounts) }))
    .sort((a, b) => order.indexOf(a.value) - order.indexOf(b.value)
      || b.count - a.count || a.label.localeCompare(b.label, 'zh-CN'));
}

export function sortItems(rows: StorageRow[], order: Order) {
  return [...rows].sort(({ item: a }, { item: b }) => {
    if (order === 'largest') return b.bytes - a.bytes;
    if (order === 'smallest') return a.bytes - b.bytes;
    if (order === 'expiry') return a.expiresAt - b.expiresAt;
    return ((a.deletedAt || a.refs[0]!.time) - (b.deletedAt || b.refs[0]!.time)) * (order === 'oldest' ? 1 : -1);
  });
}

export function durationText(ms: number) {
  if (!(ms > 0)) return '—';
  const seconds = Math.round(ms / 1000);
  return Math.floor(seconds / 60) + ':' + String(seconds % 60).padStart(2, '0');
}

export function dateInput(ms: number) {
  const d = new Date(ms);
  return [d.getFullYear(), String(d.getMonth() + 1).padStart(2, '0'), String(d.getDate()).padStart(2, '0')].join('-');
}

export function parseRange(key: RangeKey, values: string[]): Bounds | null {
  const pair = values.map((s, i) => {
    if (!s.trim()) return null;
    if (key !== 'date') return Number(s);
    return new Date(s + (i ? 'T23:59:59.999' : 'T00:00:00')).getTime();
  }) as Bounds;
  if (pair.some(v => v !== null && (!Number.isFinite(v) || v < 0))) return null;
  return pair[0] !== null && pair[1] !== null && pair[0] > pair[1] ? null : pair;
}

export function rangeLabel(key: RangeKey, [a, b]: Bounds) {
  const fmt = (n: number) => key === 'date' ? dateInput(n) : String(n);
  const unit = { date: '', size: ' MB', duration: ' 秒' }[key];
  const interval = a === null ? '≤ ' + fmt(b!) : b === null ? '≥ ' + fmt(a) : fmt(a) + ' – ' + fmt(b);
  return ranges[key] + ' ' + interval + unit;
}

/**
 * 为重复检测结果生成默认推荐勾选集合：
 * 每组保留排序首位（建议保留项），仅自动勾选其余无异常且未收藏的副本，严守收藏保护规则。
 */
export function recommendedDuplicateSelection(groups: DuplicateGroup[]): Set<string> {
  const picked = new Set<string>();
  for (const group of groups) {
    for (const item of group.items.slice(1)) {
      if (!item.problem && !item.favorite) picked.add(item.id);
    }
  }
  return picked;
}

/** 统计有多少个重复组中所有可用副本均被勾选（即未留下至少 1 份保留副本）。 */
export function unprotectedDuplicateGroups(groups: DuplicateGroup[], selected: Set<string>): number {
  let count = 0;
  for (const group of groups) {
    const eligible = group.items.filter(item => !item.problem);
    if (eligible.length > 0 && eligible.every(item => selected.has(item.id))) count++;
  }
  return count;
}

/** 当资料库清单发生变化（移入回收站、收藏、备注更新等）后，就地同步重复检测分组，移除不足 2 份的组。 */
export function reconcileDuplicateReport(
  report: DuplicateScanReport,
  currentItems: StorageItem[],
): DuplicateScanReport {
  const activeById = new Map<string, StorageItem>();
  for (const item of currentItems) {
    if (!item.deletedAt) activeById.set(item.id, item);
  }
  const groups: DuplicateGroup[] = [];
  for (const group of report.groups) {
    const kept = group.items
      .map(item => activeById.get(item.id))
      .filter((item): item is StorageItem => !!item);
    if (kept.length < 2) continue;
    groups.push({
      ...group,
      items: kept,
      reclaimableBytes: group.bytes * (kept.length - 1),
    });
  }
  groups.sort((a, b) => b.reclaimableBytes - a.reclaimableBytes || b.bytes - a.bytes || a.hash.localeCompare(b.hash));
  return {
    ...report,
    groups,
    duplicateFiles: groups.reduce((n, g) => n + (g.items.length - 1), 0),
    reclaimableBytes: groups.reduce((n, g) => n + g.reclaimableBytes, 0),
  };
}
