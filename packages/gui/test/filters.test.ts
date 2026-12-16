import { describe, test, expect } from 'bun:test';
import {
  EMPTY_FILTERS, activeFilterCount,
  FilterState, kdaOf, kdOf, matchDurationSec, normalizeVisibleFilters, videoTotalDuration,
  sanitizePersistedFilters,
  agentCn, mapCn, mapImageUrl, heroImageUrl, fmtMap, fmtMatchDuration,
} from '../src/utils/filters.ts';
import { applyFilters, facetValueCounts, pruneUnavailableCategories } from '../src/utils/filter-engine.ts';
import { endOfSelectedDayForFilter } from '../src/utils/date-picker.ts';
import { lookupAgentAsset, lookupMapAsset } from '../src/utils/valorant-assets.ts';
import { matchRoomType, matchAchievement } from '../src/utils/match-metadata.ts';
import { loadRefreshScanMode, saveRefreshScanMode } from '../src/stores/filter.ts';
import type { MatchRecord, VideoItem } from '@wonderful-ui/parser';

function mkVideo(overrides: Partial<VideoItem> = {}): VideoItem {
  return {
    video_id: 'v1', video_isProcessing: false,
    video_src: 'Z:\\v.mp4', video_duration: 120, video_fps: 60,
    video_resolution: '1920x1080', video_name: '击杀集锦',
    video_poster: 'Z:\\v.jpg', video_ext: '.mp4',
    video_time: 0, video_size: 2_000_000, video_level: '3',
    video_type: '击杀集锦', video_hash: '', cover_hash: '',
    template_id: '', is_upload: false,
    ...overrides,
  };
}

function mkMatch(overrides: Partial<MatchRecord> = {}): MatchRecord {
  const video = overrides.videos ? overrides.videos[0]! : mkVideo();
  return {
    matches_id: 'm1',
    matches_time: new Date('2026-06-15').getTime(),
    map: { map_id: '/Game/Maps/Jam/Jam' },
    agent: { agent_id: 'a1', agent_name: 'Jett' },
    stats: {
      kills: 20, deaths: 10, assists: 5, score: 300,
      has_won: true, mode_name: '', rounds_won: 13, rounds_lost: 8,
      game_level: '150',
    },
    openID: '123',
    mode: 'competitive',
    minRoundId: 0,
    gameStartTime: '2026-06-15T10:00:00Z',
    gameEndTime: '2026-06-15T10:35:00Z',
    videos: [video],
    career: { hero_name: '捷风', map_name: '莲华古城', game_mode: '竞技模式' },
    ...overrides,
  };
}

const m1 = mkMatch();

describe('room and achievement categories', () => {
  test('room type follows the explicit mode token and treats all other records as non-custom', () => {
    const custom = mkMatch({ mode: ' CustomGame ', career: { game_mode: '团队乱斗' } });
    const normal = mkMatch({ mode: 'hurm', career: { game_mode: '团队乱斗' } });
    const range = mkMatch({ mode: 'shootingrange', stats: { ...m1.stats, mode_name: '/Game/GameModes/ShootingRange/CustomGame' } });
    const missing = mkMatch({ mode: '' });
    expect([custom, normal, range, missing].map(matchRoomType)).toEqual(['custom', 'non-custom', 'non-custom', 'non-custom']);
    expect(applyFilters([custom, normal, range, missing], { ...EMPTY_FILTERS, roomTypes: ['custom'] })).toEqual([custom]);
    expect(applyFilters([custom, normal, range, missing], { ...EMPTY_FILTERS, roomTypes: ['non-custom'] })).toEqual([normal, range, missing]);
    expect(applyFilters([custom, normal, range], { ...EMPTY_FILTERS, modes: ['团队乱斗'], roomTypes: ['custom'] })).toEqual([custom]);
  });
  test('combined room, source and achievement filters share correct facet counts and preserve facts', () => {
    const custom = mkMatch({ mode: 'customgame', library_metadata: { achievement: 'normal' }, library_sources: [{ id: 'import:fixture', label: '导入设备' }] });
    const unknown = mkMatch({ mode: 'customgame' });
    const award = mkMatch({ mode: 'hurm', library_metadata: { achievement: 'svp' } });
    const records = [custom, unknown, award];
    expect(facetValueCounts(records, EMPTY_FILTERS, 'achievements')).toEqual(new Map([['other', 2], ['svp', 1]]));
    expect(facetValueCounts(records, { ...EMPTY_FILTERS, roomTypes: ['custom'], query: 'no-match' }, 'roomTypes')).toEqual(new Map([['custom', 2], ['non-custom', 1]]));
    expect(facetValueCounts(records, { ...EMPTY_FILTERS, roomTypes: ['custom'] }, 'achievements')).toEqual(new Map([['other', 2]]));
    expect(applyFilters(records, { ...EMPTY_FILTERS, roomTypes: ['custom'], achievements: ['other'], sources: ['import:fixture'] })).toEqual([custom]);
    expect([custom, unknown, award].map(matchAchievement)).toEqual(['normal', 'unknown', 'svp']);
  });
  test('saved legacy achievements migrate to other once and room selections round-trip', () => {
    const state = sanitizePersistedFilters({ achievements: ['normal', 'unknown', 'other', 'mvp', 'svp', 'bad'], roomTypes: ['custom', 'custom', 'all', false], heroes: ['捷风'] });
    expect(state.achievements).toEqual(['other', 'mvp', 'svp']);
    expect(state.roomTypes).toEqual(['custom']);
    expect(state.heroes).toEqual(['捷风']);
    expect(sanitizePersistedFilters(JSON.parse(JSON.stringify(state)))).toEqual(state);
    expect(sanitizePersistedFilters({ achievements: ['unknown'] }).achievements).toEqual(['other']);
    expect(sanitizePersistedFilters({ achievements: ['normal'] }).achievements).toEqual(['other']);
    expect(sanitizePersistedFilters({}).roomTypes).toEqual([]);
    expect(pruneUnavailableCategories([mkMatch()], state).roomTypes).toEqual([]);
    expect(activeFilterCount({ ...EMPTY_FILTERS, roomTypes: ['custom'], achievements: ['other'] })).toBe(2);
  });
});

describe('source device filters', () => {
  test('merged matches count once in each source and combine with other filters', () => {
    const local = mkMatch({ matches_id: 'local' });
    const imported = mkMatch({ matches_id: 'imported', library_sources: [{ id: 'import:one', label: '旧电脑' }] });
    const both = mkMatch({ matches_id: 'both', library_sources: [{ id: 'local', label: '本机' }, { id: 'import:one', label: '旧电脑' }] });
    const matches = [local, imported, both];
    expect(applyFilters(matches, { ...EMPTY_FILTERS, sources: ['local'] }).map(m => m.matches_id)).toEqual(['local', 'both']);
    expect(applyFilters(matches, { ...EMPTY_FILTERS, sources: ['import:one'] }).map(m => m.matches_id)).toEqual(['imported', 'both']);
    expect(applyFilters(matches, { ...EMPTY_FILTERS, sources: ['local', 'import:one'] })).toHaveLength(3);
    expect(applyFilters(matches, { ...EMPTY_FILTERS, sources: ['import:one'], results: ['loss'] })).toHaveLength(0);
    expect(facetValueCounts(matches, EMPTY_FILTERS, 'sources')).toEqual(new Map([['local', 2], ['import:one', 2]]));
  });
  test('old filter preferences upgrade and source ids persist safely', () => {
    expect(sanitizePersistedFilters({ heroes: ['捷风'] }).sources).toEqual([]);
    expect(sanitizePersistedFilters({ sources: ['local', 'import:one', 'local', null] }).sources).toEqual(['local', 'import:one']);
  });
});
const m2 = mkMatch({
  matches_id: 'm2',
  agent: { agent_id: 'a2', agent_name: 'Sage' },
  career: { hero_name: '贤者', map_name: '深海明珠', game_mode: '竞技模式' },
  map: { map_id: '/Game/Maps/Pitt/Pitt' },
  stats: {
    kills: 5, deaths: 20, assists: 10, score: 100,
    has_won: false, mode_name: '', rounds_won: 5, rounds_lost: 13,
    game_level: '80',
  },
  matches_time: new Date('2026-06-10').getTime(),
  mode: 'competitive',
});
const m3 = mkMatch({
  matches_id: 'm3',
  agent: { agent_id: 'a1', agent_name: 'Jett' },
  stats: {
    kills: 30, deaths: 5, assists: 2, score: 400,
    has_won: true, mode_name: '', rounds_won: 13, rounds_lost: 2,
    game_level: '200',
  },
  matches_time: new Date('2026-01-01').getTime(),
  career: { hero_name: '捷风', map_name: '亚海悬城', game_mode: '极速模式' },
  map: { map_id: '/Game/Maps/Ascent/Ascent' },
  mode: 'swiftplay',
});
const all = [m1, m2, m3];

describe('EMPTY_FILTERS', () => {
  test('returns all matches when no filters active', () => {
    const result = applyFilters(all, EMPTY_FILTERS);
    expect(result.length).toBe(3);
  });
});

describe('refresh scan mode persistence', () => {
  test('loads only the known full value and otherwise defaults to incremental', () => {
    expect(loadRefreshScanMode({ getItem: () => 'full' })).toBe('full');
    expect(loadRefreshScanMode({ getItem: () => 'incremental' })).toBe('incremental');
    expect(loadRefreshScanMode({ getItem: () => 'corrupt' })).toBe('incremental');
    expect(loadRefreshScanMode(null)).toBe('incremental');
  });

  test('storage failures never break store initialization or an in-memory mode change', () => {
    const storage = {
      getItem(): string | null { throw new Error('storage disabled'); },
      setItem(): void { throw new Error('storage disabled'); },
    };

    expect(loadRefreshScanMode(storage)).toBe('incremental');
    expect(() => saveRefreshScanMode('full', storage)).not.toThrow();
  });
});

describe('categorical filter', () => {
  test('heroes OR: 捷风 returns m1 and m3', () => {
    const fs: FilterState = { ...EMPTY_FILTERS, heroes: ['捷风'] };
    const result = applyFilters(all, fs);
    expect(result.length).toBe(2);
    expect(result.map(m => m.matches_id).sort()).toEqual(['m1', 'm3']);
  });

  test('heroes OR with en fallback: Jett also matches via agent_name', () => {
    const fs: FilterState = { ...EMPTY_FILTERS, heroes: ['Jett'] };
    const result = applyFilters(all, fs);
    expect(result.length).toBe(2);
  });

  test('results: win returns 2 matches', () => {
    const fs: FilterState = { ...EMPTY_FILTERS, results: ['win'] };
    expect(applyFilters(all, fs).length).toBe(2);
  });

  test('results: loss returns 1 match', () => {
    const fs: FilterState = { ...EMPTY_FILTERS, results: ['loss'] };
    expect(applyFilters(all, fs).length).toBe(1);
  });

  test('cross-category AND: 捷风 + 莲华古城 returns only m1', () => {
    const fs: FilterState = { ...EMPTY_FILTERS, heroes: ['捷风'], maps: ['莲华古城'] };
    const result = applyFilters(all, fs);
    expect(result.length).toBe(1);
    expect(result[0]!.matches_id).toBe('m1');
  });

  test('modes: swiftplay returns m3', () => {
    const fs: FilterState = { ...EMPTY_FILTERS, modes: ['极速模式'] };
    const result = applyFilters(all, fs);
    expect(result.length).toBe(1);
    expect(result[0]!.matches_id).toBe('m3');
  });

  test('videoTypes matches when any video has the type', () => {
    const fs: FilterState = { ...EMPTY_FILTERS, videoTypes: ['击杀集锦'] };
    expect(applyFilters(all, fs).length).toBe(3); // all matches have "击杀集锦" video
  });
});

describe('dynamic facets', () => {
  test('counts every moment type once per match, not just the first montage', () => {
    const first = mkMatch({
      videos: [mkVideo(), mkVideo({ video_type: '三杀时刻' }),
        mkVideo({ video_type: '三杀时刻' }), mkVideo({ video_type: '五杀时刻' })],
    });
    const second = mkMatch({ matches_id: 'm2',
      videos: [mkVideo(), mkVideo({ video_type: '四杀时刻' })],
    });
    const matches = [first, second];
    const counts = facetValueCounts(matches, EMPTY_FILTERS, 'videoTypes');
    expect(counts.get('击杀集锦')).toBe(2);
    for (const type of ['三杀时刻', '四杀时刻', '五杀时刻']) {
      expect(counts.get(type)).toBe(1);
      const selected = { ...EMPTY_FILTERS, videoTypes: [type] };
      expect(pruneUnavailableCategories(matches, selected).videoTypes).toEqual([type]);
    }
    expect(applyFilters(matches, { ...EMPTY_FILTERS, videoTypes: ['三杀时刻', '四杀时刻'] })).toEqual(matches);
    expect(applyFilters(matches, { ...EMPTY_FILTERS, videoTypes: ['五杀时刻'] })).toEqual([first]);
    expect(facetValueCounts(matches, { ...EMPTY_FILTERS, videoTypes: ['五杀时刻'] }, 'videoTypes')).toEqual(counts);
  });

  test('new mode is filterable and searchable without a career display name', () => {
    const arena = mkMatch({ matches_id: 'arena', mode: 'abilitydraftarena', career: {} });
    const matches = [m1, arena];
    expect(facetValueCounts(matches, EMPTY_FILTERS, 'modes').get('异变轮战')).toBe(1);
    expect(applyFilters(matches, { ...EMPTY_FILTERS, modes: ['异变轮战'] })).toEqual([arena]);
    expect(applyFilters(matches, { ...EMPTY_FILTERS, query: '异变轮战' })).toEqual([arena]);
  });

  test('map selection narrows available heroes', () => {
    const fs: FilterState = { ...EMPTY_FILTERS, maps: ['莲华古城'] };
    expect([...facetValueCounts(all, fs, 'heroes').keys()]).toEqual(['捷风']);
  });

  test('hero selection narrows available maps in reverse', () => {
    const fs: FilterState = { ...EMPTY_FILTERS, heroes: ['捷风'] };
    expect([...facetValueCounts(all, fs, 'maps').keys()].sort()).toEqual(['亚海悬城', '莲华古城']);
  });

  test('prunes category selections that no longer exist in current scope', () => {
    const fs: FilterState = { ...EMPTY_FILTERS, maps: ['莲华古城'], heroes: ['贤者'] };
    const pruned = pruneUnavailableCategories(all, fs);
    expect(pruned.maps).toEqual(['莲华古城']);
    expect(pruned.heroes).toEqual([]);
  });
});

describe('numeric range filter', () => {
  test('kills [15,25] includes boundary values', () => {
    const fs: FilterState = { ...EMPTY_FILTERS, kills: [15, 25] };
    const result = applyFilters(all, fs);
    expect(result.length).toBe(1);
    expect(result[0]!.matches_id).toBe('m1');
  });

  test('kills [null, 15] returns m2 only', () => {
    const fs: FilterState = { ...EMPTY_FILTERS, kills: [null, 15] };
    const result = applyFilters(all, fs);
    expect(result.map(m => m.matches_id)).toEqual(['m2']);
  });

  test('score [200, null] includes 300 and 400', () => {
    const fs: FilterState = { ...EMPTY_FILTERS, score: [200, null] };
    expect(applyFilters(all, fs).length).toBe(2);
  });

  test('kda range filters ratio', () => {
    // m1: (20+5)/10 = 2.5, m2: (5+10)/20 = 0.75, m3: (30+2)/5 = 6.4
    const fs: FilterState = { ...EMPTY_FILTERS, kda: [1, 3] };
    const result = applyFilters(all, fs);
    expect(result.length).toBe(1);
    expect(result[0]!.matches_id).toBe('m1');
  });

  test('roundsWon range', () => {
    const fs: FilterState = { ...EMPTY_FILTERS, roundsWon: [13, 13] };
    const result = applyFilters(all, fs);
    expect(result.length).toBe(2); // m1 and m3 both have 13 rounds won
  });

  test('videoCount range', () => {
    const fs: FilterState = { ...EMPTY_FILTERS, videoCount: [1, 1] };
    expect(applyFilters(all, fs).length).toBe(3); // all have 1 video
  });
});

describe('date range', () => {
  test('date picker end date includes the full selected day', () => {
    const end = endOfSelectedDayForFilter(new Date(2026, 5, 15));
    const d = new Date(end);
    expect(d.getFullYear()).toBe(2026);
    expect(d.getMonth()).toBe(5);
    expect(d.getDate()).toBe(15);
    expect(d.getHours()).toBe(23);
    expect(d.getMinutes()).toBe(59);
    expect(d.getSeconds()).toBe(59);
    expect(d.getMilliseconds()).toBe(999);
  });

  test('dateRange narrows to 2026-06 matches', () => {
    const jun1 = new Date('2026-06-01').getTime();
    const jul1 = new Date('2026-07-01').getTime();
    const fs: FilterState = { ...EMPTY_FILTERS, dateRange: [jun1, jul1] };
    const result = applyFilters(all, fs);
    expect(result.length).toBe(2); // m1 + m2
  });

  test('dateRange with only lower bound', () => {
    const mar1 = new Date('2026-03-01').getTime();
    const fs: FilterState = { ...EMPTY_FILTERS, dateRange: [mar1, null] };
    expect(applyFilters(all, fs).length).toBe(2); // m1 + m2 in June
  });
});

describe('empty result', () => {
  test('contradictory filters return empty', () => {
    const fs: FilterState = {
      ...EMPTY_FILTERS,
      heroes: ['捷风'],
      kills: [50, 100],
    };
    expect(applyFilters(all, fs).length).toBe(0);
  });
});

describe('derived values', () => {
  test('kdaOf computes correctly', () => {
    expect(kdaOf(m1)).toBeCloseTo(2.5, 1); // (20+5)/10
    expect(kdaOf(m2)).toBeCloseTo(0.75, 2); // (5+10)/20
    expect(kdaOf(m3)).toBeCloseTo(6.4, 1); // (30+2)/5
  });

  test('kdOf computes correctly', () => {
    expect(kdOf(m1)).toBe(2); // 20/10
    expect(kdOf(m2)).toBe(0.25); // 5/20
    expect(kdOf(m3)).toBe(6); // 30/5
  });

  test('matchDurationSec computes correctly', () => {
    expect(matchDurationSec(m1)).toBe(35 * 60); // 35 min
  });

  test('fmtMatchDuration / matchDurationSec parse ACLOS local wall-clock strings', () => {
    // ACLOS writes "YYYY-MM-DD HH:mm:ss.mmm" (space, no Z). Must not rely on
    // implementation-defined Date("…") parsing.
    const m = mkMatch({
      gameStartTime: '2026-06-08 21:55:16.535',
      gameEndTime: '2026-06-08 22:25:16.535',
    });
    expect(matchDurationSec(m)).toBe(30 * 60);
    expect(fmtMatchDuration(m)).toBe('30:00');
  });

  test('videoTotalDuration sums', () => {
    expect(videoTotalDuration(m1)).toBe(120);
  });

  test('kdaOf handles 0 deaths gracefully', () => {
    const m = mkMatch({ stats: { ...m1.stats, deaths: 0, kills: 10, assists: 2 } });
    const v = kdaOf(m);
    expect(v).toBeGreaterThan(0);
    expect(Number.isFinite(v)).toBe(true);
  });
});

describe('activeFilterCount', () => {
  test('empty filters = 0', () => {
    expect(activeFilterCount(EMPTY_FILTERS)).toBe(0);
  });

  test('1 hero + 1 range = 2', () => {
    const fs: FilterState = { ...EMPTY_FILTERS, heroes: ['捷风'], kills: [10, 20] };
    expect(activeFilterCount(fs)).toBe(2);
  });

  test('query counts as 1', () => {
    const fs: FilterState = { ...EMPTY_FILTERS, query: '捷风' };
    expect(activeFilterCount(fs)).toBe(1);
  });

  test('multiple selections in one category count each', () => {
    const fs: FilterState = { ...EMPTY_FILTERS, heroes: ['捷风', '贤者'] };
    expect(activeFilterCount(fs)).toBe(2);
  });
});

describe('visible filter normalization', () => {
  test('clears hidden legacy numeric filters', () => {
    const fs: FilterState = { ...EMPTY_FILTERS, deaths: [1, 3], score: [200, null], kills: [20, null] };
    const normalized = normalizeVisibleFilters(fs);
    expect(normalized.deaths).toEqual([null, null]);
    expect(normalized.score).toEqual([null, null]);
    expect(normalized.kills).toEqual([20, null]);
  });

  test('sanitizes malformed persisted categories and ranges', () => {
    const normalized = sanitizePersistedFilters({
      heroes: [' 捷风 ', null, '', '捷风', 42],
      maps: { bad: true },
      results: ['win', 'bogus', 1],
      achievements: ['svp', 'other'],
      kills: ['20', 'not-a-number'],
      kda: [5, 2],
      dateRange: [Number.NaN, Number.POSITIVE_INFINITY],
      query: 42,
    });

    expect(normalized.heroes).toEqual(['捷风']);
    expect(normalized.maps).toEqual([]);
    expect(normalized.results).toEqual(['win']);
    expect(normalized.achievements).toEqual(['svp', 'other']);
    expect(normalized.kills).toEqual([20, null]);
    expect(normalized.kda).toEqual([2, 5]);
    expect(normalized.dateRange).toEqual([null, null]);
    expect(normalized.query).toBe('');
    expect(activeFilterCount(normalized)).toBe(6);

    normalized.heroes.push('贤者');
    expect(sanitizePersistedFilters({}).heroes).toEqual([]);
    expect(EMPTY_FILTERS.heroes).toEqual([]);
  });
});

describe('literal keyword search', () => {
  test('legacy player preferences do not narrow the library after upgrading', () => {
    const fs = sanitizePersistedFilters({ playerQuery: 'OldQuery', playerMode: 'exact', queryMode: 'exact', heroes: ['捷风'] });
    expect(fs).not.toHaveProperty('playerQuery');
    expect(fs).not.toHaveProperty('playerMode');
    expect(fs).not.toHaveProperty('queryMode');
    expect(applyFilters(all, fs).length).toBe(2);
  });
  test('query matches CN hero name', () => {
    const fs: FilterState = { ...EMPTY_FILTERS, query: '捷风' };
    const result = applyFilters(all, fs);
    expect(result.length).toBe(2); // m1 + m3
  });

  test('query matches EN hero name', () => {
    const fs: FilterState = { ...EMPTY_FILTERS, query: 'Sage' };
    const result = applyFilters(all, fs);
    expect(result.length).toBe(1);
    expect(result[0]!.matches_id).toBe('m2');
  });

  test('query matches CN map name', () => {
    const fs: FilterState = { ...EMPTY_FILTERS, query: '深海明珠' };
    const result = applyFilters(all, fs);
    expect(result.length).toBe(1);
    expect(result[0]!.matches_id).toBe('m2');
  });

  test('query matches CN mode', () => {
    const fs: FilterState = { ...EMPTY_FILTERS, query: '极速模式' };
    const result = applyFilters(all, fs);
    expect(result.length).toBe(1);
    expect(result[0]!.matches_id).toBe('m3');
  });

  test('query matches match ID', () => {
    const fs: FilterState = { ...EMPTY_FILTERS, query: 'm2' };
    const result = applyFilters(all, fs);
    expect(result.length).toBe(1);
    expect(result[0]!.matches_id).toBe('m2');
  });

  test('query combines with categorical filters', () => {
    const fs: FilterState = { ...EMPTY_FILTERS, query: '捷风', results: ['win'] };
    const result = applyFilters(all, fs);
    expect(result.length).toBe(2); // both m1 and m3 are Jett + win
  });

  test('empty query returns all', () => {
    const fs: FilterState = { ...EMPTY_FILTERS, query: '' };
    expect(applyFilters(all, fs).length).toBe(3);
  });
});

describe('career-missing map/agent fallbacks', () => {
  test('mapCn/fmtMap resolve Skirmish_A and RangeV2', () => {
    expect(fmtMap('/Game/Maps/Duel/Duel_1/Skirmish_A')).toBe('斗牛 1');
    expect(fmtMap('/Game/Maps/Duel/Duel_Heady/Skirmish_E')).toBe('斗牛 5');
    expect(fmtMap('/Game/Maps/PovegliaV2/RangeV2')).toBe('靶场');
    expect(fmtMap('/Game/Maps/HURM/HURM_Helix/HURM_Helix')).toBe('渔市');
    expect(fmtMap('/Game/Maps/HURM/HURM_Alley/HURM_Alley')).toBe('商街');
    expect(fmtMap('/Game/Maps/HURM/HURM_Bowl/HURM_Bowl')).toBe('古城');
    expect(fmtMap('/Game/Maps/HURM/HURM_Yard/HURM_Yard')).toBe('小镇');
    expect(fmtMap('/Game/Maps/HURM/HURM_HighTide/HURM_HighTide')).toBe('乱次元');
  });

  test('agentCn falls back to CN when career.hero_name empty', () => {
    const m = mkMatch({
      agent: { agent_id: 'x', agent_name: 'Jett' },
      career: { hero_name: '', map_name: '', map_image: '', hero_image: '' },
      map: { map_id: '/Game/Maps/Duel/Duel_1/Skirmish_A' },
    });
    expect(agentCn(m)).toBe('捷风');
    expect(mapCn(m)).toBe('斗牛 1');
    expect(heroImageUrl(m)).toBe(lookupAgentAsset('Jett')?.image);
    expect(mapImageUrl(m)).toBe(lookupMapAsset('/Game/Maps/Duel/Duel_1/Skirmish_A')?.image);
  });

  test('canonical values win over inconsistent career values for known entities', () => {
    const m = mkMatch({
      agent: { agent_id: 'x', agent_name: 'Jett' },
      career: {
        hero_name: '自定义',
        map_name: '自定义图',
        map_image: 'https://example.com/m.png',
        hero_image: 'https://example.com/h.png',
      },
      map: { map_id: '/Game/Maps/Ascent/Ascent' },
    });
    expect(agentCn(m)).toBe('捷风');
    expect(mapCn(m)).toBe('亚海悬城');
    expect(mapImageUrl(m)).toBe(lookupMapAsset('/Game/Maps/Ascent/Ascent')?.image);
    expect(heroImageUrl(m)).toBe(lookupAgentAsset('Jett')?.image);
  });
});

describe('search uses visible labels, exact tags and literal per-video terms', () => {
  const openID = crypto.randomUUID();
  const tag = String(Math.floor(Math.random() * 90000) + 10000);
  const nick = '合成' + crypto.randomUUID().slice(0, 6);
  const m = mkMatch({ openID, matches_id: crypto.randomUUID(), mode: 'customgame',
    videos: [mkVideo({ video_src: 'a.mp4' }), mkVideo({ video_src: 'b.mp4', video_type: '四杀时刻', video_name: '四杀时刻' })] });
  const ctx = { accounts: new Map([[openID, { nick, tag, customName: '测试账户' }]]),
    marks: new Map([['a.mp4', { note: '决胜局 翻盘' }]]) };
  const search = (query: string) => applyFilters([m], { ...EMPTY_FILTERS, query }, ctx);

  test('account tag and nickname work without indexing paths or hidden ids', () => {
    for (const query of [tag, '#' + tag, nick, nick + '#' + tag, '测试账户', 'jEtT']) {
      expect(search(query)).toEqual([m]);
    }
    for (const query of ['#' + tag.slice(1), 'mua', '/Maps/', 'game/maps', 'jtt', openID]) {
      expect(search(query)).toEqual([]);
    }
  });

  test('only the original match id or its prefix can match imported ids', () => {
    const imported = { ...m, matches_id: 'history:' + crypto.randomUUID(), source_match_id: m.matches_id };
    for (const query of [m.matches_id, m.matches_id.slice(0, 9)]) {
      expect(applyFilters([imported], { ...EMPTY_FILTERS, query })).toEqual([imported]);
    }
    for (const query of [imported.matches_id, m.matches_id.slice(2), m.matches_id.slice(0, -1) + '!']) {
      expect(applyFilters([imported], { ...EMPTY_FILTERS, query })).toEqual([]);
    }
  });

  test('all words must match, with video type and note on the same recording', () => {
    expect(search('  捷风   决胜局 翻盘 击杀')).toEqual([m]);
    expect(search('四杀')).toEqual([m]);
    expect(search('翻盘 四杀')).toHaveLength(0);
    expect(search('翻盘 捷丰')).toHaveLength(0);
  });

  test('hash-prefixed words still match video notes and missing video paths do not pollute hit paths', async () => {
    const { searchMatch, keywords } = await import('../src/utils/video-search.ts');
    const hashCtx = {
      accounts: ctx.accounts,
      marks: new Map([['a.mp4', { note: '#高光 1v4 残局' }]]),
    };
    const hit = searchMatch(m, keywords('#高光'), hashCtx);
    expect(hit).not.toBeNull();
    expect(hit?.paths).toEqual(new Set(['a.mp4']));

    const missingMatch = mkMatch({
      openID,
      matches_id: crypto.randomUUID(),
      videos: [
        mkVideo({ video_id: 'v1', video_src: '', video_type: '五杀时刻', video_name: '五杀时刻' }),
        mkVideo({ video_id: 'v2', video_src: '', video_type: '击杀集锦', video_name: '击杀集锦' }),
      ],
    });
    const missingHit = searchMatch(missingMatch, keywords('五杀'), ctx);
    expect(missingHit).not.toBeNull();
    expect(missingHit?.paths?.has('')).toBe(false);
    expect(missingHit?.paths?.size).toBe(0);
  });

  test('former account names, former tags, match notes and matchMarks filter work together', async () => {
    const { searchMatch, keywords } = await import('../src/utils/video-search.ts');
    const { matchMarkKey } = await import('../src/utils/storage.ts');
    const { matchMarkFacetCounts } = await import('../src/utils/filter-engine.ts');
    const { sanitizePersistedFilters, activeFilterSummary } = await import('../src/utils/filters.ts');

    const richCtx = {
      accounts: new Map([[openID, { nick, tag, customName: '测试账户', formerNames: ['旧时风雪#77889'] }]]),
      marks: ctx.marks,
      matchMarks: new Map([[matchMarkKey(m), { favorite: true, note: '五排晋级赛 #逆转' }]]),
    };

    // 搜索曾用名昵称、完整曾用名与精确旧 #标签
    expect(applyFilters([m], { ...EMPTY_FILTERS, query: '旧时风雪' }, richCtx)).toEqual([m]);
    expect(applyFilters([m], { ...EMPTY_FILTERS, query: '旧时风雪#77889' }, richCtx)).toEqual([m]);
    expect(applyFilters([m], { ...EMPTY_FILTERS, query: '#77889' }, richCtx)).toEqual([m]);
    expect(applyFilters([m], { ...EMPTY_FILTERS, query: '#7788' }, richCtx)).toEqual([]);
    expect(searchMatch(m, keywords('旧时风雪'), richCtx)?.reason).toContain('曾用名');

    // 搜索对局备注（含 # 关键词）
    expect(applyFilters([m], { ...EMPTY_FILTERS, query: '五排晋级赛' }, richCtx)).toEqual([m]);
    expect(applyFilters([m], { ...EMPTY_FILTERS, query: '#逆转' }, richCtx)).toEqual([m]);
    expect(searchMatch(m, keywords('晋级赛'), richCtx)?.reason).toContain('对局备注');

    // 对局标记筛选与分面计数、摘要、持久化清理
    const mOther = mkMatch({ openID, matches_id: crypto.randomUUID() });
    const favOnly = applyFilters([m, mOther], { ...EMPTY_FILTERS, matchMarks: ['favorite'] }, richCtx);
    expect(favOnly).toEqual([m]);
    const counts = matchMarkFacetCounts([m, mOther], EMPTY_FILTERS, richCtx);
    expect(counts.get('favorite')).toBe(1);
    expect(counts.get('noted')).toBe(1);
    expect(activeFilterSummary({ ...EMPTY_FILTERS, matchMarks: ['favorite', 'noted'] })).toContain('已收藏对局');
    expect(sanitizePersistedFilters({ matchMarks: ['favorite', 'invalid', 'favorite'] }).matchMarks).toEqual(['favorite']);
  });
});
