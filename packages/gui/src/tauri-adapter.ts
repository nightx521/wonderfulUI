import { invoke as tauriInvoke, convertFileSrc as tauriConvertFileSrc } from '@tauri-apps/api/core';
import { listen as tauriListen } from '@tauri-apps/api/event';
import type { MatchRecord, RoundItem, VideoItem } from '@wonderful-ui/parser';
import type { LibraryStats } from './utils/library-stats.ts';

export type UnlistenFn = () => void;

type InvokeArgs = Record<string, unknown> | undefined;
type Listener<T> = (event: { payload: T }) => void;

declare global {
  interface Window {
    __TAURI_INTERNALS__?: unknown;
    __WUI_DEBUG__?: {
      enabled: boolean;
      mode: 'browser';
      emit<T>(event: string, payload: T): void;
      getLibrary(): unknown;
    };
  }
}

function hasTauriRuntime(): boolean {
  return typeof window !== 'undefined' && !!window.__TAURI_INTERNALS__;
}

function wantsDebugRuntime(): boolean {
  if (typeof window === 'undefined') return false;
  const params = new URLSearchParams(window.location.search);
  return params.has('debug') || params.get('runtime') === 'browser';
}

export const isBrowserDebugRuntime =
  typeof window !== 'undefined' && (wantsDebugRuntime() || !hasTauriRuntime());

const mockEventListeners = new Map<string, Set<Listener<unknown>>>();
let mockMobileStatus = { running:false, generation:null as string|null, url:null as string|null,
  qrSvg:null as string|null, rememberDevices:false, pending:[] as {id:string;name:string;ip:string;remainingSeconds?:number}[], devices:[] as {id:string;name:string;ip:string;connected?:boolean;remembered?:boolean}[] };

function emitMockEvent<T>(event: string, payload: T): void {
  const listeners = mockEventListeners.get(event);
  if (!listeners) return;
  for (const listener of listeners) listener({ payload });
}

function deepClone<T>(value: T): T {
  if (typeof structuredClone === 'function') return structuredClone(value);
  return JSON.parse(JSON.stringify(value)) as T;
}

function svgData(label: string, bg: string, fg: string): string {
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 480 270">
      <rect width="480" height="270" fill="${bg}"/>
      <path d="M0 218 120 112 216 164 314 66 480 206v64H0z" fill="${fg}" opacity=".34"/>
      <circle cx="382" cy="72" r="42" fill="${fg}" opacity=".5"/>
      <text x="28" y="236" fill="#f2eee8" font-family="MiSans, 'MiSansLatin', 'PingFang SC', 'Microsoft YaHei', sans-serif" font-size="38" font-weight="700">${label}</text>
    </svg>`,
  )}`;
}

const now = Date.parse('2026-06-20T22:10:00+08:00');
const ascentMap = svgData('亚海悬城', '#24201d', '#df4f45');
const bindMap = svgData('源工重镇', '#20231f', '#62c97f');
const jettHero = svgData('捷风', '#1f2428', '#c6bfb6');
const sovaHero = svgData('猎枭', '#24211e', '#d9b75f');
const modeIcon = svgData('竞技', '#211d1a', '#df4f45');
const posterKill = svgData('击杀集锦', '#211b19', '#df4f45');
const posterDeath = svgData('死亡集锦', '#171615', '#90877e');
const posterMoment = svgData('三杀时刻', '#1c211d', '#62c97f');

function eventExt(input: {
  eventTime: string;
  killer: string;
  killed: string;
  agent: string;
  weapon: string;
  killerIsMe: number;
  killedIsMe: number;
  shotPart: number;
  assistNum?: number;
}): Record<string, unknown> {
  return {
    EventName: 'Shot',
    EventTime: input.eventTime,
    KillerPlayerName: input.killer,
    KilledPlayerName: input.killed,
    AgentName: input.agent,
    WeaponSkinName: input.weapon,
    KillerIsMe: input.killerIsMe,
    KilledIsMe: input.killedIsMe,
    GetShotRolePart: input.shotPart,
    AssistNum: input.assistNum ?? 0,
  };
}

function roundWithEvents(events: Array<{ id: string; s: number; type: 'kill' | 'death'; ext: Record<string, unknown> }>): RoundItem {
  return {
    round_id: 'debug-round-1',
    round_duration: 82000,
    round_sTime: 0,
    round_honors: [],
    round_clips: [{
      clip_id: 'debug-clip-1',
      clip_duration: 82000,
      clip_sTime: 0,
      clip_events: events.map(e => ({
        event_id: e.id,
        event_sTime: e.s,
        event_type: e.type,
        event_ext: e.ext,
      })),
    }],
  };
}

function video(
  id: string,
  type: string,
  name: string,
  poster: string,
  rounds?: RoundItem[],
): VideoItem {
  return {
    video_id: id,
    video_src: `D:\\WonderfulUIDebug\\${id}.mp4`,
    video_duration: 82000,
    video_fps: 60,
    video_resolution: '1440x1080',
    video_name: name,
    video_poster: poster,
    video_ext: '.mp4',
    video_time: now,
    video_size: 58 * 1024 * 1024,
    video_level: '3',
    video_type: type,
    video_hash: `${id}-hash`,
    cover_hash: `${id}-cover`,
    template_id: 'debug-template',
    clips_count: rounds ? 1 : 0,
    is_upload: false,
    rounds,
  };
}

const debugRounds = roundWithEvents([
  {
    id: 'debug-kill-1',
    s: 12400,
    type: 'kill',
    ext: eventExt({
      eventTime: '2026-06-20 22:14:18.120',
      killer: 'DebugPlayer#0001',
      killed: '训练靶标#9102',
      agent: 'Jett',
      weapon: 'AssaultRifle_AK_PrimaryAsset.Default__AssaultRifle_AK_PrimaryAsset_C',
      killerIsMe: 1,
      killedIsMe: 0,
      shotPart: 1,
    }),
  },
  {
    id: 'debug-death-1',
    s: 43800,
    type: 'death',
    ext: eventExt({
      eventTime: '2026-06-20 22:17:42.240',
      killer: '对面雷兹#7777',
      killed: 'DebugPlayer#0001',
      agent: 'Jett',
      weapon: 'Shotgun_Auto_PrimaryAsset.Default__Shotgun_Auto_PrimaryAsset_C',
      killerIsMe: 0,
      killedIsMe: 1,
      shotPart: 0,
    }),
  },
]);

const fullMatches: MatchRecord[] = [
  {
    matches_id: 'debug-match-20260620-001',
    matches_time: now,
    map: { map_id: '/Game/Maps/Ascent/Ascent', map_name: '亚海悬城', map_image: ascentMap },
    agent: { agent_id: 'debug-agent-jett', agent_name: 'Jett' },
    stats: {
      kills: 24,
      assists: 7,
      deaths: 14,
      score: 6210,
      has_won: true,
      mode_name: '/Game/GameModes/Bomb/BombGameMode.BombGameMode_C',
      rounds_won: 13,
      rounds_lost: 9,
      game_level: '141',
    },
    openID: 'debug-openid-main',
    mode: 'competitive',
    minRoundId: 1,
    gameStartTime: '2026-06-20 22:12:00',
    gameEndTime: '2026-06-20 22:44:00',
    videos: [
      video('debug-kill-montage', '击杀集锦', '捷风 击杀集锦', posterKill, [debugRounds]),
      video('debug-death-montage', '死亡集锦', '捷风 死亡集锦', posterDeath, [debugRounds]),
      video('debug-triple-moment', '三杀时刻', '捷风 三杀时刻', posterMoment, [debugRounds]),
    ],
    career: {
      hero_name: '捷风',
      hero_image: jettHero,
      map_name: '亚海悬城',
      map_image: ascentMap,
      game_mode: '竞技模式',
      game_mode_icon: modeIcon,
    },
  },
  {
    matches_id: 'debug-match-20260619-002',
    matches_time: now - 86_400_000,
    map: { map_id: '/Game/Maps/Duality/Duality', map_name: '源工重镇', map_image: bindMap },
    agent: { agent_id: 'debug-agent-sova', agent_name: 'Sova' },
    stats: {
      kills: 15,
      assists: 12,
      deaths: 17,
      score: 4890,
      has_won: false,
      mode_name: '/Game/GameModes/Bomb/BombGameMode.BombGameMode_C',
      rounds_won: 11,
      rounds_lost: 13,
      game_level: '136',
    },
    openID: 'debug-openid-alt',
    mode: 'competitive',
    minRoundId: 1,
    gameStartTime: '2026-06-19 21:04:00',
    gameEndTime: '2026-06-19 21:40:00',
    videos: [
      video('debug-sova-kill-montage', '击杀集锦', '猎枭 击杀集锦', posterKill, []),
      video('debug-sova-clutch', '残局时刻', '猎枭 残局时刻', posterMoment, []),
    ],
    career: {
      hero_name: '猎枭',
      hero_image: sovaHero,
      map_name: '源工重镇',
      map_image: bindMap,
      game_mode: '竞技模式',
      game_mode_icon: modeIcon,
    },
  },
];

let accountOrder = ['debug-openid-main', 'debug-openid-alt'];
let customNames = new Map<string, string>();

function accountPayload() {
  const base = [
    {
      openid: 'debug-openid-main',
      path: 'D:\\WonderfulUIDebug\\WonderfulDb\\debug-openid-main',
      matchCount: fullMatches.filter(m => m.openID === 'debug-openid-main').length,
      nick: 'DebugPlayer',
      tag: '0001',
      formerNames: ['昔日旧名#9527'],
      customName: customNames.get('debug-openid-main') || undefined,
      achievements: [{ matchesId: 'debug-match-20260620-001', achvType: 'mvp', typeStr: 'MVP' }],
    },
    {
      openid: 'debug-openid-alt',
      path: 'D:\\WonderfulUIDebug\\WonderfulDb\\debug-openid-alt',
      matchCount: fullMatches.filter(m => m.openID === 'debug-openid-alt').length,
      nick: '浏览器样本',
      tag: '1420',
      customName: customNames.get('debug-openid-alt') || undefined,
      achievements: [{ matchesId: 'debug-match-20260619-002', achvType: 'svp', typeStr: 'SVP' }],
    },
  ];
  return accountOrder
    .map(id => base.find(account => account.openid === id))
    .filter((account): account is NonNullable<typeof account> => !!account);
}

// Browser demonstrations only. No filesystem or native storage is involved.
let demoDays = 7;
const demoMatchMarks = new Map<string, { openid: string; matchId: string; favorite: boolean; note: string }>();
const demoItems = fullMatches.flatMap(m => m.videos.map(v => ({
  id: v.video_id, bytes: v.video_size, name: v.video_name, note: '', favorite: false, problem: null,
  deletedAt: 0, expiresAt: 0, purged: false,
  refs: [{ account: m.openID, matchId: m.matches_id, videoId: v.video_id,
    path: v.video_src, kind: v.video_type, durationMs: v.video_duration, map: m.map.map_name, time: m.matches_time }],
})));

function demoMatch(match: MatchRecord) {
  const videos = match.videos.filter(v => !demoItems.some(i => i.id === v.video_id && i.deletedAt));
  return { ...match, videos, wui_cleared: match.videos.length > 0 && !videos.length };
}

function strippedMatches(): MatchRecord[] {
  return deepClone(fullMatches).map(demoMatch).map(match => ({
    ...match,
    videos: match.videos.map(({ rounds: _rounds, ...videoWithoutRounds }) => videoWithoutRounds),
  }));
}

function loadResult() {
  return {
    dir: 'D:\\WonderfulUIDebug\\WonderfulDb',
    accounts: accountPayload(),
    matches: strippedMatches(),
    totalErrors: 0,
  };
}

function libraryStats(): LibraryStats {
  const accounts = accountPayload().map(account => {
    const matches = fullMatches.filter(match => match.openID === account.openid);
    return {
      openid: account.openid,
      label: account.customName || (account.nick && account.tag ? `${account.nick}#${account.tag}` : account.nick || account.openid),
      matchCount: matches.length,
      videoCount: matches.reduce((sum, match) => sum + match.videos.length, 0),
      sourceBytes: 1024 * 1024 * matches.length,
      sourcePath: account.path,
      parseError: null,
    };
  });
  return {
    sourceBytes: 4 * 1024 * 1024,
    libraryDbBytes: 768 * 1024,
    assetCacheBytes: 512 * 1024,
    logBytes: 18 * 1024,
    videosBytes: fullMatches.reduce((sum, match) => sum + match.videos.reduce((n, v) => n + v.video_size, 0), 0),
    missingVideosBytes: 0,
    totalVideos: fullMatches.reduce((sum, match) => sum + match.videos.length, 0),
    missingVideos: 0,
    totalAccounts: accounts.length,
    accounts,
    recentScans: [{
      id: 'debug-scan-1',
      trigger: 'browser_debug',
      status: 'ok',
      startedAt: now - 12_000,
      finishedAt: now - 7_000,
      durationMs: 5000,
      matchesSeen: fullMatches.length,
      videosSeen: fullMatches.reduce((sum, match) => sum + match.videos.length, 0),
      eventsSeen: 2,
      errorsSeen: 0,
      message: 'browser debug fixture',
    }],
    assetKinds: [
      { kind: 'hero_image', count: 2, bytes: 64 * 1024 },
      { kind: 'map_image', count: 2, bytes: 128 * 1024 },
      { kind: 'game_mode_icon', count: 1, bytes: 12 * 1024 },
    ],
  };
}

function startMockBootEvents(): void {
  window.setTimeout(() => emitMockEvent('wui://phase', { phase: 'scanning' }), 20);
  window.setTimeout(() => emitMockEvent('wui://account_started', { current: 1, total: 2 }), 45);
  window.setTimeout(() => emitMockEvent('wui://account_loaded', { current: 1, total: 2 }), 80);
  window.setTimeout(() => emitMockEvent('wui://account_loaded', { current: 2, total: 2 }), 120);
  window.setTimeout(() => emitMockEvent('wui://scrape_summary', { matches: fullMatches.length }), 150);
  window.setTimeout(() => emitMockEvent('wui://startup_refresh_finished', { status: 'finished' }), 155);
  window.setTimeout(() => emitMockEvent('wui://phase', { phase: 'loading_view' }), 180);
}

async function mockInvoke<T>(cmd: string, args?: InvokeArgs): Promise<T> {
  await new Promise(resolve => window.setTimeout(resolve, 30));
  switch (cmd) {
    case 'storage_days':
      if (args?.days === 7 || args?.days === 30) demoDays = args.days;
      return demoDays as T;
    case 'storage_item_by_path': {
      const path = String(args?.path ?? '');
      const item = demoItems.find(i => !i.purged && !i.deletedAt && i.refs.some(r => r.path === path));
      if (!item) throw new Error('文件已变化，请刷新后重试');
      return deepClone(item) as T;
    }
    case 'storage_toggle_favorite': {
      const path = String(args?.path ?? '');
      const item = demoItems.find(i => !i.purged && !i.deletedAt && i.refs.some(r => r.path === path));
      if (!item) throw new Error('文件已变化，请刷新后重试');
      if (item.problem) throw new Error(item.problem);
      item.favorite = Boolean(args?.favorite);
      return deepClone(item) as T;
    }
    case 'storage_note': {
      const item = demoItems.find(i => i.id === args?.id && !i.purged);
      if (!item) throw new Error('视频不存在');
      item.note = String(args?.note ?? '');
      return undefined as T;
    }
    case 'storage_marks':
      return Object.fromEntries(demoItems.filter(i => !i.deletedAt && (i.favorite || i.note))
        .map(i => [i.refs[0]!.path, { favorite: i.favorite, note: i.note }])) as T;
    case 'storage_match_marks':
      return deepClone([...demoMatchMarks.values()].filter(v => v.favorite || v.note)) as T;
    case 'storage_match_note': {
      const openid = String(args?.openid ?? '');
      const matchId = String(args?.matchId ?? '');
      const note = String(args?.note ?? '').trim();
      const key = `${openid}\0${matchId}`;
      const prev = demoMatchMarks.get(key) ?? { openid, matchId, favorite: false, note: '' };
      const next = { ...prev, note };
      if (!next.favorite && !next.note) demoMatchMarks.delete(key);
      else demoMatchMarks.set(key, next);
      return deepClone(next) as T;
    }
    case 'storage_match_favorite': {
      const openid = String(args?.openid ?? '');
      const matchId = String(args?.matchId ?? '');
      const favorite = Boolean(args?.favorite);
      const cascade = Boolean(args?.cascadeVideos);
      const key = `${openid}\0${matchId}`;
      const prev = demoMatchMarks.get(key) ?? { openid, matchId, favorite: false, note: '' };
      const next = { ...prev, favorite };
      if (!next.favorite && !next.note) demoMatchMarks.delete(key);
      else demoMatchMarks.set(key, next);
      const updatedPaths: string[] = [];
      if (cascade) {
        for (const item of demoItems) {
          if (item.purged || item.deletedAt || item.problem) continue;
          if (!item.refs.some(r => r.account === openid && r.matchId === matchId)) continue;
          if (favorite || item.favorite) {
            item.favorite = favorite;
            if (item.refs[0]?.path) updatedPaths.push(item.refs[0].path);
          }
        }
      }
      return deepClone({
        mark: next,
        videosUpdated: updatedPaths.length,
        videosSkipped: 0,
        updatedPaths,
      }) as T;
    }
    case 'storage_inventory':
      return deepClone({ items: demoItems.filter(i => !i.purged), days: demoDays }) as T;
    case 'storage_cancel': return undefined as T;
    case 'storage_cancel_duplicates': return undefined as T;
    case 'storage_scan_duplicates': {
      const active = demoItems.filter(i => !i.purged && !i.deletedAt && !i.problem);
      const requestedGroups = typeof window !== 'undefined'
        ? Number(new URLSearchParams(window.location.search).get('dupGroups') || 0)
        : 0;
      if (requestedGroups >= 2 && active.length >= 2) {
        const groups = Array.from({ length: requestedGroups }, (_, idx) => {
          const base = active[idx % active.length]!;
          const size = (40 + (idx % 12) * 15) * 1024 * 1024;
          const makeCopy = (copyIndex: number) => ({
            ...deepClone(base),
            id: `demo-dup-g${idx}-c${copyIndex}`,
            name: `group_${String(idx + 1).padStart(2, '0')}_copy_${copyIndex + 1}.mp4`,
            bytes: size,
            favorite: false,
            note: copyIndex === 0 && idx % 3 === 0 ? `第 ${idx + 1} 组保留备注` : '',
            refs: [{
              ...deepClone(base.refs[0]!),
              videoId: `demo-dup-v-${idx}-${copyIndex}`,
              path: `D:\\WonderfulUIDebug\\DupGroup_${String(idx + 1).padStart(2, '0')}\\clip_${copyIndex + 1}.mp4`,
            }],
          });
          return {
            hash: `demo-dup-hash-${idx}`,
            bytes: size,
            reclaimableBytes: size,
            items: [makeCopy(0), makeCopy(1)],
          };
        });
        return deepClone({
          groups,
          scannedFiles: requestedGroups * 2 + 10,
          hashedFiles: requestedGroups * 2,
          skippedFiles: 1,
          duplicateFiles: requestedGroups,
          reclaimableBytes: groups.reduce((n, g) => n + g.reclaimableBytes, 0),
          cancelled: false,
        }) as T;
      }
      const pair = active.slice(0, 2);
      const groups = pair.length === 2
        ? [{
            hash: 'demo-duplicate-sha256',
            bytes: pair[0]!.bytes,
            reclaimableBytes: pair[0]!.bytes,
            items: [...pair].sort((a, b) => Number(b.favorite) - Number(a.favorite) || Number(!!b.note) - Number(!!a.note)),
          }]
        : [];
      return deepClone({
        groups,
        scannedFiles: active.length,
        hashedFiles: pair.length,
        skippedFiles: 0,
        duplicateFiles: groups.reduce((n, g) => n + g.items.length - 1, 0),
        reclaimableBytes: groups.reduce((n, g) => n + g.reclaimableBytes, 0),
        cancelled: false,
      }) as T;
    }
    case 'storage_preview':
      if (args?.id) throw new Error('预览需要桌面版');
      return '' as T;
    case 'storage_apply': {
      const items = demoItems.filter(i => Array.isArray(args?.ids) && args.ids.includes(i.id));
      const movedIds: string[] = [];
      for (const item of items) {
        if (args?.action === 'favorite') item.favorite = true;
        if (args?.action === 'unfavorite') item.favorite = false;
        if (args?.action === 'trash' && (!item.favorite ||
          (Array.isArray(args.confirmedFavorites) && args.confirmedFavorites.includes(item.id)))) {
          movedIds.push(item.id);
          item.deletedAt = Date.now();
          item.expiresAt = item.deletedAt + demoDays * 86400000;
        }
        if (args?.action === 'restore') item.deletedAt = item.expiresAt = 0;
        if (args?.action === 'purge' && item.deletedAt) {
          item.purged = true;
          item.note = '';
          item.favorite = false;
        }
      }
      return { movedIds, done: args?.action === 'trash' ? movedIds.length : items.length, bytes: items.reduce((n, i) => n + i.bytes, 0), failures: [], cancelled: false } as T;
    }
    case 'select_import_directory':
    case 'preview_history_import':
    case 'commit_history_import':
      throw new Error('导入需要 Windows 桌面应用，请在桌面版使用此功能。');
    case 'cancel_history_import': return undefined as T;
    case 'scan_shell':
      startMockBootEvents();
      return deepClone({
        accounts: accountPayload(),
        dir: 'D:\\WonderfulUIDebug\\WonderfulDb',
        totalErrors: 0,
      }) as T;
    case 'scan_all':
    case 'load_library':
    case 'scrape_library':
      return deepClone(loadResult()) as T;
    case 'get_match_rounds': {
      const matchId = args?.matchId;
      const match = fullMatches.find(item => item.matches_id === matchId);
      if (!match) throw new Error(`debug match not found: ${String(matchId)}`);
      return deepClone(demoMatch(match)) as T;
    }
    case 'check_project_update':
      return null as T;
    case 'cache_asset':
      return String(args?.url ?? '') as T;
    case 'cache_assets': {
      const entries = Array.isArray(args?.entries) ? args.entries as Array<{ url?: unknown }> : [];
      const result: Record<string, string> = {};
      for (const entry of entries) {
        if (typeof entry.url === 'string') result[entry.url] = entry.url;
      }
      return result as T;
    }
    case 'save_account_order': {
      const next = Array.isArray(args?.openids) ? args.openids.filter((id): id is string => typeof id === 'string') : [];
      if (next.length > 0) accountOrder = next;
      return undefined as T;
    }
    case 'aclos_status':
      // In browser debug, fake "ACLOS is here with accounts" so the
      // dashboard is exercised. Pass ?debug=1&onboarding=1 in the URL to
      // exercise the first-run screen instead.
      if (typeof window !== 'undefined' && new URLSearchParams(window.location.search).get('onboarding') === '1') {
        return deepClone({
          dir: 'D:\\WonderfulUIDebug\\WonderfulDb (missing)',
          dirExists: false,
          hasAccounts: false,
        }) as T;
      }
      return deepClone({
        dir: 'D:\\WonderfulUIDebug\\WonderfulDb',
        dirExists: true,
        hasAccounts: true,
      }) as T;
    case 'rename_account': {
      const openid = typeof args?.openid === 'string' ? args.openid : '';
      const customName = typeof args?.customName === 'string' ? args.customName.trim() : '';
      if (openid) {
        if (customName) customNames.set(openid, customName);
        else customNames.delete(openid);
      }
      return undefined as T;
    }
    case 'get_log_status':
      return deepClone({
        logDir: 'D:\\WonderfulUIDebug\\logs',
        logPath: 'D:\\WonderfulUIDebug\\logs\\wonderful-ui.log',
        size: 18 * 1024,
        modifiedMs: now,
        maxBytes: 2 * 1024 * 1024,
        latestText: [
          '1781964600.120 [INFO] browser_debug: mock scan_shell',
          '1781964601.240 [INFO] browser_debug: mock load_library',
          '1781964602.360 [INFO] browser_debug: chart fixture ready',
        ].join('\n'),
      }) as T;
    case 'get_library_stats':
      return deepClone(libraryStats()) as T;
    case 'start_share_server': {
      const sessionId = String(args?.sessionId ?? 'browser-debug-session');
      const path = typeof args?.path === 'string' ? args.path : 'D:\\WonderfulUIDebug\\debug.mp4';
      const videoName = path.split(/[\\/]/).filter(Boolean).pop() ?? 'debug.mp4';
      const url = `http://192.168.1.42:22357/w/browser-debug-${sessionId}`;
      return deepClone({
        sessionId,
        port: 22357,
        token: `browser-debug-${sessionId}`,
        url,
        lanIp: '192.168.1.42',
        qrSvg: `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 40"><rect width="40" height="40" fill="#fff"/><path d="M5 5h12v12H5zm18 0h12v12H23zM5 23h12v12H5zm20 2h3v3h-3zm6 0h4v10h-4zm-8 6h5v4h-5z" fill="#d23a3a"/></svg>`,
        videoName,
        videoSize: 24 * 1024 * 1024,
        startedAtUnix: Math.floor(Date.now() / 1000),
      }) as T;
    }
    case 'mobile_access_status':
      return deepClone(mockMobileStatus) as T;
    case 'stop_mobile_access':
      mockMobileStatus={...mockMobileStatus,running:false,generation:null,url:null,qrSvg:null,pending:[],devices:mockMobileStatus.devices.filter(d=>d.remembered).map(d=>({...d,connected:false}))};
      return deepClone(mockMobileStatus) as T;
    case 'start_mobile_access':
      mockMobileStatus={...mockMobileStatus,running:true,generation:'debug-mobile',url:'http://192.168.1.42:22358/#pair=browser-debug',qrSvg:'<svg xmlns="http://www.w3.org/2000/svg" width="220" height="220" viewBox="0 0 220 220"><rect width="220" height="220" fill="white"/><path d="M20 20h60v60H20Zm120 0h60v60h-60ZM20 140h60v60H20Zm90-30h20v20h-20Zm30 0h20v50h-20Zm40 30h20v60h-20Zm-70 40h50v20h-50Z" fill="black"/></svg>',pending:[{id:'debug-phone',name:'安卓手机',ip:'192.168.1.50'}],devices:[]};
      return deepClone(mockMobileStatus) as T;
    case 'decide_mobile_device': {
      const device=mockMobileStatus.pending.find(d=>d.id===args?.id);
      if(device&&args?.allow)mockMobileStatus.devices.push({...device,connected:true,remembered:mockMobileStatus.rememberDevices});
      mockMobileStatus.pending=mockMobileStatus.pending.filter(d=>d.id!==args?.id);
      return deepClone(mockMobileStatus) as T;
    }
    case 'revoke_mobile_device':
      mockMobileStatus.devices=mockMobileStatus.devices.filter(d=>d.id!==args?.id);
      return deepClone(mockMobileStatus) as T;
    case 'set_mobile_remember':
      mockMobileStatus.rememberDevices=!!args?.remember;
      mockMobileStatus.devices=mockMobileStatus.devices.filter(d=>d.connected || mockMobileStatus.rememberDevices).map(d=>({...d,remembered:mockMobileStatus.rememberDevices}));
      return deepClone(mockMobileStatus) as T;
    case 'acknowledge_record_warnings':
      return undefined as T;
    case 'refresh_mobile_invite':
      return deepClone(mockMobileStatus) as T;
    case 'stop_share_server':
      return { stopped: true, activeDownloads: 0 } as T;
    case 'inspect_share_port':
      return [] as T;
    case 'release_share_port':
      return undefined as T;
    case 'play_video':
    case 'open_external_url':
    case 'reveal_in_explorer':
    case 'reveal_logs_dir':
    case 'log_event':
      console.info(`[WonderfulUI debug] ${cmd}`, args ?? {});
      return undefined as T;
    default:
      throw new Error(`Unhandled browser debug command: ${cmd}`);
  }
}

export async function invoke<T>(cmd: string, args?: InvokeArgs): Promise<T> {
  if (isBrowserDebugRuntime) return mockInvoke<T>(cmd, args);
  return tauriInvoke<T>(cmd, args);
}

export function convertFileSrc(path: string): string {
  if (isBrowserDebugRuntime) return path;
  return tauriConvertFileSrc(path);
}

export async function listen<T>(event: string, handler: Listener<T>): Promise<UnlistenFn> {
  if (!isBrowserDebugRuntime) return tauriListen<T>(event, handler);
  const listeners = mockEventListeners.get(event) ?? new Set<Listener<unknown>>();
  listeners.add(handler as Listener<unknown>);
  mockEventListeners.set(event, listeners);
  return () => {
    listeners.delete(handler as Listener<unknown>);
    if (listeners.size === 0) mockEventListeners.delete(event);
  };
}

if (isBrowserDebugRuntime) {
  window.__WUI_DEBUG__ = {
    enabled: true,
    mode: 'browser',
    emit: emitMockEvent,
    getLibrary: () => deepClone(loadResult()),
  };
  document.documentElement.dataset.wuiRuntime = 'browser-debug';
  console.info('[WonderfulUI] Browser debug runtime enabled');
}
