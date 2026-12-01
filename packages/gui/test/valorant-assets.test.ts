import { describe, expect, test } from 'bun:test';
import type { MatchRecord } from '@wonderful-ui/parser';
import { applyFilters, facetValueCounts } from '../src/utils/filter-engine.ts';
import { EMPTY_FILTERS } from '../src/utils/filters.ts';
import {
  VALORANT_AGENTS,
  VALORANT_GAME_MODES,
  VALORANT_MAPS,
} from '../src/utils/generated/valorant-metadata.zh-CN.ts';
import {
  collectMatchAssetEntries,
  lookupAgentAsset,
  lookupGameModeAsset,
  lookupMapAsset,
  resolveMatchAgentLabel,
  resolveMatchAssetUrl,
  resolveMatchMapLabel,
  resolveMatchModeLabel,
} from '../src/utils/valorant-assets.ts';

function match(overrides: Partial<MatchRecord> = {}): MatchRecord {
  return {
    matches_id: 'metadata-test',
    matches_time: 0,
    map: { map_id: '/Game/Maps/Jam/Jam' },
    agent: { agent_id: '', agent_name: 'Jett' },
    stats: {
      kills: 0,
      assists: 0,
      deaths: 0,
      score: 0,
      has_won: false,
      mode_name: '',
      rounds_won: 0,
      rounds_lost: 0,
      game_level: '',
    },
    openID: '',
    mode: '',
    minRoundId: 0,
    gameStartTime: '',
    gameEndTime: '',
    videos: [],
    ...overrides,
  };
}

describe('generated Valorant metadata', () => {
  test('has unique stable identities and bundled image paths', () => {
    expect(VALORANT_AGENTS.length).toBeGreaterThan(20);
    expect(VALORANT_MAPS.length).toBeGreaterThan(20);
    expect(new Set(VALORANT_AGENTS.map(agent => agent.uuid)).size).toBe(VALORANT_AGENTS.length);
    expect(new Set(VALORANT_MAPS.map(map => map.uuid)).size).toBe(VALORANT_MAPS.length);
    expect(new Set(VALORANT_MAPS.map(map => map.mapUrl.toLowerCase())).size).toBe(VALORANT_MAPS.length);
    expect(VALORANT_GAME_MODES.length).toBeGreaterThan(10);
    for (const record of [...VALORANT_AGENTS, ...VALORANT_MAPS, ...VALORANT_GAME_MODES]) {
      expect(record.cn.trim()).not.toBe('');
      expect(record.image).toMatch(/^\/valorant\/(agents|maps|gamemodes)\/v\d+-[a-f0-9]{64}\.webp$/);
      expect(record.sourceSha256).toMatch(/^[a-f0-9]{64}$/);
    }
  });

  test('contains current agents and canonical map names', () => {
    expect(lookupAgentAsset('Hush')?.cn).toBe('遐思');
    expect(lookupAgentAsset('Paprika')?.cn).toBe('遐思');
    expect(lookupAgentAsset('遐思')?.image).toBe(lookupAgentAsset('Hush')?.image);
    expect(lookupAgentAsset('Miks')?.cn).toBe('迷核');
    expect(lookupAgentAsset('Veto')?.cn).toBe('禁灭');
    expect(lookupMapAsset('/Game/Maps/Jam/Jam')?.cn).toBe('莲华古城');
    expect(lookupMapAsset('/Game/Maps/PovegliaV2/RangeV2')?.cn).toBe('靶场');
  });

  test('shares content-addressed files for byte-identical source images', () => {
    const basicTraining = lookupMapAsset('/Game/Maps/NPEV2/NPEV2');
    const rangeV2 = lookupMapAsset('/Game/Maps/PovegliaV2/RangeV2');
    expect(basicTraining?.sourceSha256).toBe(rangeV2?.sourceSha256);
    expect(basicTraining?.image).toBe(rangeV2?.image);

    const records = [...VALORANT_AGENTS, ...VALORANT_MAPS, ...VALORANT_GAME_MODES];
    expect(new Set(records.map(record => record.image)).size).toBeLessThan(records.length);
  });
});

describe('canonical match resolution', () => {
  test('resolves the hybrid robot identity and bundled portrait by name and UUID', () => {
    const robot = lookupAgentAsset('AbilityDraftAgent');
    expect(robot?.uuid).toBe('773f0c78-4486-752b-68ef-4585d7f4b848');
    expect(robot?.uuid).not.toBe(lookupAgentAsset('KAY/O')?.uuid);
    expect(robot?.cn).toBe('轮战机器人');
    for (const agent of [
      { agent_name: 'AbilityDraftAgent', agent_id: '' },
      { agent_name: '', agent_id: robot!.uuid },
    ]) {
      const value = match({ agent, career: { hero_image: 'https://example.com/stale.png' } });
      expect(resolveMatchAgentLabel(value)).toBe('轮战机器人');
      expect(resolveMatchAssetUrl(value, 'hero_image')).toBe(robot?.image);
      expect(collectMatchAssetEntries([value])).toEqual([]);
    }
  });

  test('resolves Gauntlet from ACLOS tokens, game paths and names', () => {
    for (const value of [
      match({ mode: 'abilitydraftarena' }),
      match({ stats: { ...match().stats, mode_name: '/Game/GameModes/AbilityDraftArena/AbilityDraftArenaGameMode.AbilityDraftArenaGameMode_C' } }),
      match({ career: { game_mode: 'Gauntlet: Glitched' } }),
      match({ career: { game_mode: '异变轮战' } }),
    ]) {
      expect(resolveMatchModeLabel(value)).toBe('异变轮战');
      expect(lookupGameModeAsset(value)?.uuid).toBe('106cc7b7-444a-14e5-4ac6-5eadb9864b67');
      expect(resolveMatchAssetUrl(value, 'game_mode_icon')).toMatch(/^\/valorant\/gamemodes\//);
    }
    expect(resolveMatchModeLabel(match({ career: { game_mode: '竞技模式' } }))).toBe('竞技模式');
    expect(resolveMatchModeLabel(match({ mode: 'unknown-mode' }))).toBe('');
  });

  test('resolved modes share display, search and filter names without changing room type', () => {
    const sourceMode = (mode: string, mode_name: string) =>
      match({ mode, stats: { ...match().stats, mode_name } });
    const competitive = sourceMode('competitive', '/Game/GameModes/Bomb/competitive');
    const imported = sourceMode('', '竞技模式');
    const custom = sourceMode('customgame', '/Game/GameModes/_Development/Swiftplay_EndOfRoundCredits/CustomGame');
    const unspecified = sourceMode('customgame', '/CustomGame');
    const records = [competitive, imported, custom, unspecified];
    expect(records.map(resolveMatchModeLabel)).toEqual(['竞技模式', '竞技模式', '极速模式', '']);
    expect(applyFilters(records, { ...EMPTY_FILTERS, modes: ['竞技模式'] })).toEqual([competitive, imported]);
    expect(applyFilters(records, { ...EMPTY_FILTERS, query: '竞技模式' })).toContain(competitive);
    expect(facetValueCounts(records, EMPTY_FILTERS, 'modes').get('竞技模式')).toBe(2);
    expect(applyFilters(records, { ...EMPTY_FILTERS, modes: ['极速模式'], roomTypes: ['custom'] })).toEqual([custom]);
  });

  test('known identities override stale or mismatched ACLOS display fields', () => {
    const value = match({
      agent: {
        agent_id: 'add6443a-41bd-e414-f6ad-e58d267f4e95',
        agent_name: 'Sova',
      },
      career: {
        hero_name: '错误特工',
        hero_image: 'https://example.com/hero.png',
        map_name: '亚海悬城',
        map_image: 'https://example.com/map.png',
      },
    });

    expect(resolveMatchAgentLabel(value)).toBe('捷风');
    expect(resolveMatchMapLabel(value)).toBe('莲华古城');
    expect(resolveMatchAssetUrl(value, 'hero_image')).toBe(lookupAgentAsset('Jett')?.image);
    expect(resolveMatchAssetUrl(value, 'map_image')).toBe(lookupMapAsset('/Game/Maps/Jam/Jam')?.image);
    expect(collectMatchAssetEntries([value])).toEqual([]);
  });

  test('unknown identities retain labels but never fetch remote images at runtime', () => {
    const value = match({
      map: { map_id: '/Game/Maps/Future/Future', map_name: '未来地图' },
      agent: { agent_id: 'future-agent-id', agent_name: 'FutureAgent' },
      career: {
        hero_name: '未来特工',
        hero_image: 'https://example.com/future-agent.png',
        map_image: 'https://example.com/future-map.png',
      },
    });

    expect(resolveMatchAgentLabel(value)).toBe('未来特工');
    expect(resolveMatchMapLabel(value)).toBe('未来地图');
    expect(resolveMatchAssetUrl(value, 'hero_image')).toBeUndefined();
    expect(resolveMatchAssetUrl(value, 'map_image')).toBeUndefined();
  });

  test('rejects protocol-relative and network-capable unknown image fallbacks', () => {
    for (const source of [
      '//example.com/future.png',
      '///example.com/future.png',
      '/\\\\example.com/future.png',
      'data:image/svg+xml,<svg xmlns="http://www.w3.org/2000/svg"/>',
    ]) {
      const value = match({
        map: { map_id: '/Game/Maps/Future/Future' },
        career: { map_image: source },
      });
      expect(resolveMatchAssetUrl(value, 'map_image')).toBeUndefined();
    }

    const localFixture = match({
      map: { map_id: '/Game/Maps/Future/Future' },
      career: { map_image: '/fixtures/future-map.png' },
    });
    expect(resolveMatchAssetUrl(localFixture, 'map_image')).toBe('/fixtures/future-map.png');

    const rasterData = match({
      map: { map_id: '/Game/Maps/Future/Future' },
      career: { map_image: 'data:image/png;base64,iVBORw0KGgo=' },
    });
    expect(resolveMatchAssetUrl(rasterData, 'map_image'))
      .toBe('data:image/png;base64,iVBORw0KGgo=');
  });

  test('resolves a bundled game-mode icon from the internal mode path', () => {
    const value = match({
      stats: {
        ...match().stats,
        mode_name: '/Game/GameModes/Bomb/BombGameMode.BombGameMode_C',
      },
      mode: 'competitive',
      career: { game_mode_icon: 'https://example.com/mode.png' },
    });
    expect(lookupGameModeAsset(value)?.cn).toBe('标准');
    expect(resolveMatchAssetUrl(value, 'game_mode_icon'))
      .toBe(lookupGameModeAsset(value)?.image);
  });
});
