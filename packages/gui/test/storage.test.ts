import { expect, test } from 'bun:test';
import { DAY, expiryText, filterItems, matchKey, protectedMatch, totalSize } from '../src/utils/storage.ts';
import type { StorageItem, StorageFilter } from '../src/utils/storage.ts';
import type { MatchRecord } from '@wonderful-ui/parser';

const now = 1000 * DAY;
const account = crypto.randomUUID();
const matchId = crypto.randomUUID();
const ref = { account, matchId, time: now - 31 * DAY, videoId: 'v', kind: '死亡集锦', path: '', map: '' };
const base: StorageItem = {
  id: 'clip', name: 'clip.mp4', refs: [ref], favorite: false, bytes: 128 * 1024 ** 2,
  deletedAt: 0, expiresAt: 0, problem: null,
};
const query: StorageFilter = {
  tab: 'library', scope: null, account: '', kind: '', age: 0, minMiB: 0, safe: false, order: 'largest',
};
const other = { ...ref, account: crypto.randomUUID() };

test('scoped match selection and cleanup filters cannot cross account boundaries', () => {
  const items = [base, { ...base, id: 'shared', refs: [ref, other] }, { ...base, id: 'other', refs: [other] }];
  const scope = new Set([matchKey(account, matchId)]);
  expect(filterItems(items, { ...query, scope, age: 30, minMiB: 100, kind: ref.kind }, new Set(), now)).toEqual([base]);
  expect(filterItems(items, { ...query, scope, kinds: ['击杀集锦'] }, new Set(), now)).toEqual([]);
  expect(filterItems(items, { ...query, account }, new Set(), now)).toEqual([base]);
  expect(filterItems(items, { ...query, age: 90 }, new Set(), now)).toEqual([]);
  expect(filterItems(items, { ...query, safe: true }, scope, now)).toEqual([items[2]!]);
  expect(totalSize(items)).toBe(3 * base.bytes);
});

test('favorites, sorting and bin deadlines use independent fields', () => {
  const saved = { ...base, id: 'favorite', favorite: true, bytes: 1 };
  const gone = { ...base, id: 'removed', deletedAt: now, expiresAt: now + DAY };
  const all = [gone, saved, base];
  expect(filterItems(all, query, new Set(), now)).toEqual([base, saved]);
  expect(filterItems(all, { ...query, tab: 'favorites' }, new Set(), now)).toEqual([saved]);
  expect(filterItems(all, { ...query, tab: 'bin' }, new Set(), now)).toEqual([gone]);
  expect(expiryText(now + 7 * DAY, now)).toBe('剩 7 天');
  expect(expiryText(now + 1, now)).toBe('剩 1 小时');
  expect(expiryText(now, now)).toContain('已到期');
});

test('only explicit achievement or multi-kill records are protected by the optional filter', () => {
  for (const achievement of ['mvp', 'svp']) {
    expect(protectedMatch({ library_metadata: { achievement }, videos: [] } as unknown as MatchRecord)).toBe(true);
  }
  for (const video_type of ['三杀时刻', '四杀时刻', '五杀时刻', '死亡集锦']) {
    expect(protectedMatch({ videos: [{ video_type }] } as MatchRecord)).toBe(video_type !== '死亡集锦');
  }
});
