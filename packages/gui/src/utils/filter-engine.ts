import type { MatchRecord } from '@wonderful-ui/parser';
import { keywords, searchMatch, type SearchContext } from './video-search.ts';
import { matchMarkKey } from './storage.ts';
import {
  createTable,
  getCoreRowModel,
  getFilteredRowModel,
  type ColumnDef,
  type ColumnFiltersState,
  type FilterFn,
} from '@tanstack/table-core';
import {
  CATEGORY_GETTERS,
  CATEGORY_KEYS,
  RANGE_GETTERS,
  RANGE_KEYS,
  type CategoryKey,
  type FilterState,
  type RangeKey,
} from './filters';

const categoryFilter: FilterFn<MatchRecord> = (row, columnId, selected: string[]) => {
  if (!selected.length) return true;
  const values = row.getValue<string[]>(columnId);
  const selectedSet = new Set(selected);
  return values.some(v => selectedSet.has(v));
};

const rangeFilter: FilterFn<MatchRecord> = (row, columnId, range: [number | null, number | null]) => {
  const [lo, hi] = range;
  if (lo === null && hi === null) return true;
  const value = row.getValue<number>(columnId);
  if (lo !== null && value < lo) return false;
  if (hi !== null && value > hi) return false;
  return true;
};

const columns: ColumnDef<MatchRecord, unknown>[] = [
  ...CATEGORY_KEYS.map(key => ({
    id: key,
    accessorFn: (m: MatchRecord) => CATEGORY_GETTERS[key](m),
    filterFn: categoryFilter,
  })),
  ...RANGE_KEYS.map(key => ({
    id: key,
    accessorFn: (m: MatchRecord) => RANGE_GETTERS[key](m),
    filterFn: rangeFilter,
  })),
];

function columnFiltersFromState(filters: FilterState): ColumnFiltersState {
  const columnFilters: ColumnFiltersState = [];
  for (const key of CATEGORY_KEYS) {
    if (filters[key].length) columnFilters.push({ id: key, value: filters[key] });
  }
  for (const key of RANGE_KEYS) {
    const [lo, hi] = filters[key];
    if (lo !== null || hi !== null) columnFilters.push({ id: key, value: filters[key] });
  }
  return columnFilters;
}

function matchMarkTags(m: MatchRecord, context?: SearchContext): ('favorite' | 'noted')[] {
  const mark = context?.matchMarks?.get(matchMarkKey(m));
  if (!mark) return [];
  const tags: ('favorite' | 'noted')[] = [];
  if (mark.favorite) tags.push('favorite');
  if (mark.note?.trim()) tags.push('noted');
  return tags;
}

function tableRows(matches: MatchRecord[], filters: FilterState, context?: SearchContext): MatchRecord[] {
  const terms = keywords(filters.query);
  const selectedMarks = filters.matchMarks ?? [];
  let data = matches;
  if (selectedMarks.length) {
    const allowed = new Set(selectedMarks);
    data = data.filter(m => matchMarkTags(m, context).some(tag => allowed.has(tag)));
  }
  if (terms.length) {
    data = data.filter(m => searchMatch(m, terms, context));
  }
  const table = createTable<MatchRecord>({
    data,
    columns,
    state: { columnFilters: columnFiltersFromState(filters) },
    onStateChange: () => {},
    renderFallbackValue: null,
    getCoreRowModel: getCoreRowModel(),
    getFilteredRowModel: getFilteredRowModel(),
  });
  return table.getFilteredRowModel().rows.map(row => row.original);
}

export function applyFilters(matches: MatchRecord[], filters: FilterState, context?: SearchContext): MatchRecord[] {
  return tableRows(matches, filters, context);
}

function valueCounts(matches: MatchRecord[], key: CategoryKey): Map<string, number> {
  const counts = new Map<string, number>();
  const getter = CATEGORY_GETTERS[key];
  for (const m of matches) {
    // A match can contain montages and several kinds of moments. Count each
    // video type once per match; hero/map/mode getters also carry lookup aliases.
    const displays = key === 'videoTypes' || key === 'sources' ? new Set(getter(m)) : [getter(m)[0]];
    for (const display of displays) {
      if (!display || /^\d+$/.test(display)) continue;
      counts.set(display, (counts.get(display) ?? 0) + 1);
    }
  }
  return counts;
}

// Facets ignore free-text search so typing a temporary query does not
// make persisted category selections disappear.
export function facetValueCounts(
  matches: MatchRecord[],
  filters: FilterState,
  key: CategoryKey,
  context?: SearchContext,
): Map<string, number> {
  return valueCounts(tableRows(matches, { ...filters, query: '', [key]: [] }, context), key);
}

/** 统计“已收藏对局”和“有对局备注”的筛选计数（遵循与其他分类相同的互不排斥分面语义）。 */
export function matchMarkFacetCounts(
  matches: MatchRecord[],
  filters: FilterState,
  context?: SearchContext,
): Map<'favorite' | 'noted', number> {
  const counts = new Map<'favorite' | 'noted', number>();
  for (const m of tableRows(matches, { ...filters, query: '', matchMarks: [] }, context)) {
    for (const tag of matchMarkTags(m, context)) {
      counts.set(tag, (counts.get(tag) ?? 0) + 1);
    }
  }
  return counts;
}

export function rangeBounds(matches: MatchRecord[], key: RangeKey): [number, number] {
  const getter = RANGE_GETTERS[key];
  let min = Infinity;
  let max = -Infinity;
  for (const m of matches) {
    const value = getter(m);
    if (value < min) min = value;
    if (value > max) max = value;
  }
  if (!Number.isFinite(min)) return [0, 0];
  return [min, max];
}

export function pruneUnavailableCategories(matches: MatchRecord[], filters: FilterState): FilterState {
  let next = filters;
  for (const key of CATEGORY_KEYS) {
    const selected = next[key];
    if (selected.length === 0) continue;
    const available = facetValueCounts(matches, next, key);
    const kept = selected.filter(v => available.has(v));
    if (kept.length !== selected.length) next = { ...next, [key]: kept };
  }
  return next;
}
