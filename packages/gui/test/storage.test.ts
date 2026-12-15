import { expect, test } from 'bun:test';
import {
  DAY, dateInput, durationText, emptyFilter, expiryText, facetOptions, filterItems,
  inScope, matchKey, parseRange, recommendedDuplicateSelection, reconcileDuplicateReport,
  sortItems, storageRows, totalSize, unprotectedDuplicateGroups,
  type DuplicateGroup, type DuplicateScanReport, type StorageItem,
} from '../src/utils/storage.ts';

const now = 1000 * DAY;
const account = crypto.randomUUID();
const matchId = crypto.randomUUID();
const ref = { account, matchId, time: now, videoId: 'v', kind: '死亡集锦', path: '', map: '地图甲', durationMs: 12500 };
const base: StorageItem = {
  id: 'clip', name: 'clip.mp4', refs: [ref], favorite: false, bytes: 128 * 1024 ** 2,
  deletedAt: 0, expiresAt: 0, problem: null,
};
const other = { ...ref, account: crypto.randomUUID(), kind: '三杀时刻' };
const shared = { ...base, id: 'shared', refs: [ref, other] };
const second = { ...base, id: 'other', refs: [other] };

test('every reference must qualify for scope and filters, each physical file counts once', () => {
  const scope = new Set([matchKey(account, matchId)]);
  expect(inScope(base, scope)).toBe(true);
  expect(inScope(shared, scope)).toBe(false);
  expect(inScope(base, scope, ['击杀集锦'])).toBe(false);
  const rows = storageRows([base, shared, second], new Map());
  const query = emptyFilter();
  query.account = [account];
  expect(filterItems(rows, query).map(r => r.item)).toEqual([base]);
  query.account.push(other.account);
  expect(filterItems(rows, query)).toHaveLength(3);
  expect(facetOptions(rows, query, 'map', new Map())[0]?.count).toBe(3);
  query.kind = [other.kind];
  expect(filterItems(rows, query).map(r => r.item)).toEqual([second]);
  expect(totalSize(rows.map(r => r.item))).toBe(3 * base.bytes);
});

test('multi-select unites values in one group and intersects groups, counts ignore only their own filter', () => {
  const rows = storageRows([base, second, { ...base, refs: [{ ...ref, map: '地图乙', kind: '击杀集锦' }] }], new Map());
  Object.assign(rows[0]!.facts[0]!, { hero: '甲', result: 'win', achievement: 'mvp' });
  Object.assign(rows[1]!.facts[0]!, { hero: '乙', result: 'loss', achievement: 'svp' });
  const q = emptyFilter();
  q.kind = [ref.kind];
  q.map = [ref.map];
  expect(facetOptions(rows, q, 'kind', new Map()).map(o => o.value).sort()).toEqual([ref.kind, other.kind].sort());
  q.kind.push(other.kind);
  q.achievement = ['mvp', 'svp'];
  q.hero = ['甲', '乙'];
  expect(filterItems(rows, q)).toHaveLength(2);
  q.result = ['win'];
  expect(filterItems(rows, q).map(r => r.item)).toEqual([base]);
  expect(facetOptions(rows, q, 'achievement', new Map()).find(o => o.value === 'svp')?.count).toBe(0);
});

test('local days and numeric bounds include endpoints, unknown metadata never satisfies a range', () => {
  const q = emptyFilter();
  const day = dateInput(now);
  q.date = parseRange('date', [day, day])!;
  expect(new Date(q.date[0]!).getHours()).toBe(0);
  expect(new Date(q.date[1]!).getHours()).toBe(23);
  expect(parseRange('size', ['128', ''])).toEqual([128, null]);
  expect(parseRange('size', ['129', '128'])).toBeNull();
  expect(parseRange('duration', ['-1', ''])).toBeNull();
  q.size = [128, 128];
  q.duration = [12.5, 12.5];
  const rows = storageRows([q.date[0]!, q.date[1]!, q.date[1]! + 1].map(time =>
    ({ ...base, refs: [{ ...ref, time }] })), new Map());
  expect(filterItems(rows, q)).toHaveLength(2);
  q.duration = [null, 13];
  rows[0]!.facts[0]!.duration = 0;
  expect(filterItems(rows, q)).toHaveLength(1);
  expect(durationText(0)).toBe('—');
  expect(durationText(65000)).toBe('1:05');
});

test('sorting does not mutate inventory and bin deadlines use independent fields', () => {
  const saved = { ...base, id: 'favorite', favorite: true, bytes: 1, expiresAt: now + DAY };
  const rows = storageRows([saved, base], new Map());
  expect(sortItems(rows, 'largest')[0]?.item).toBe(base);
  expect(sortItems(rows, 'smallest')[0]?.item).toBe(saved);
  expect(sortItems(rows, 'expiry')[0]?.item).toBe(base);
  expect(rows[0]?.item).toBe(saved);
  expect(expiryText(now + 7 * DAY, now)).toBe('剩 7 天');
  expect(expiryText(now + 1, now)).toBe('剩 1 小时');
  expect(expiryText(now, now)).toContain('已到期');
});

test('duplicate helpers keep one copy, protect favorites, warn on full selection and reconcile moves', () => {
  const keep: StorageItem = { ...base, id: 'keep', favorite: false };
  const copy1: StorageItem = { ...base, id: 'copy1', favorite: false };
  const copyFav: StorageItem = { ...base, id: 'copyFav', favorite: true };
  const broken: StorageItem = { ...base, id: 'broken', problem: '文件被占用' };
  const group: DuplicateGroup = {
    hash: 'h1',
    bytes: base.bytes,
    reclaimableBytes: base.bytes * 3,
    items: [keep, copy1, copyFav, broken],
  };

  // 默认勾选跳过首位保留项、跳过收藏与异常项
  const suggested = recommendedDuplicateSelection([group]);
  expect([...suggested]).toEqual(['copy1']);
  expect(unprotectedDuplicateGroups([group], suggested)).toBe(0);

  // 全部可用项均勾选时触发未保留副本告警
  const allEligible = new Set(['keep', 'copy1', 'copyFav']);
  expect(unprotectedDuplicateGroups([group], allEligible)).toBe(1);

  // 移走 copy1 和 copyFav 后，剩余 keep 和 broken（仍在活跃清单中），若再删去 broken 则整组淘汰
  const report: DuplicateScanReport = {
    groups: [group],
    scannedFiles: 4,
    hashedFiles: 4,
    skippedFiles: 0,
    duplicateFiles: 3,
    reclaimableBytes: base.bytes * 3,
    cancelled: false,
  };
  const afterPartial = reconcileDuplicateReport(report, [keep, { ...copy1, deletedAt: now }, { ...copyFav, note: '保留' }]);
  expect(afterPartial.groups).toHaveLength(1);
  expect(afterPartial.groups[0]!.items.map(i => i.id)).toEqual(['keep', 'copyFav']);
  expect(afterPartial.groups[0]!.items[1]!.note).toBe('保留');
  expect(afterPartial.duplicateFiles).toBe(1);
  expect(afterPartial.reclaimableBytes).toBe(base.bytes);

  const afterCleaned = reconcileDuplicateReport(report, [keep]);
  expect(afterCleaned.groups).toHaveLength(0);
  expect(afterCleaned.duplicateFiles).toBe(0);
  expect(afterCleaned.reclaimableBytes).toBe(0);
});
