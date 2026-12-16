import { afterEach, expect, test, vi } from 'vitest';
import { flushPromises, mount } from '@vue/test-utils';
import { createPinia, setActivePinia } from 'pinia';
import { nextTick } from 'vue';
import type { MatchRecord } from '@wonderful-ui/parser';
import { useAccountStore } from '../src/stores/account.ts';
import { matchKey } from '../src/utils/storage.ts';
import { useStorageStore } from '../src/stores/storage.ts';
import NoteEditor from '../src/components/storage/NoteEditor.vue';
import StorageManager from '../src/components/storage/StorageManager.vue';
import { invoke } from '../src/tauri-adapter.ts';

vi.mock('../src/tauri-adapter.ts', () => ({
  invoke: vi.fn(),
  listen: vi.fn(async () => () => {}),
  convertFileSrc: (value: string) => value,
}));

const account = crypto.randomUUID();
const matchId = crypto.randomUUID();
function item(id: string, favorite = false, deletedAt = 0) {
  return {
    id, name: id + '.mp4', note: '', favorite, deletedAt, expiresAt: deletedAt + 7 * 86400000, bytes: 500,
    refs: [{ account, matchId, kind: '死亡集锦', path: id + '.mp4', time: Date.now() }],
  };
}
const files = [item('favorite', true), item('clip'), item('bin', false, Date.now())];
async function setup(bin = false, items = files, single = false) {
  const pinia = createPinia();
  setActivePinia(pinia);
  if (single) {
    useAccountStore().matches = [{
      openID: account, matches_id: matchId, matches_time: Date.now(), mode: 'competitive',
      stats: { rounds_won: 13, rounds_lost: 7 }, map: {}, agent: {}, videos: [],
      library_metadata: { achievement: 'mvp' },
    } as unknown as MatchRecord];
  }
  useStorageStore().open({ tab: bin ? 'bin' : 'library', wholeMatch: single,
    scope: single ? [matchKey(account, matchId)] : undefined });
  vi.mocked(invoke).mockImplementation(async (cmd: string) => {
    if (cmd === 'storage_inventory') return { items, days: 30 };
    if (cmd === 'storage_apply') return { done: 1, bytes: 500, failures: [], cancelled: false };
    return { accounts: [], matches: [], dir: '', totalErrors: 0 };
  });
  const wrapper = mount(StorageManager, { global: { plugins: [pinia] }, attachTo: document.body });
  await flushPromises();
  return wrapper;
}
async function press(selector: string) {
  const element = document.querySelector<HTMLElement>(selector);
  expect(element, selector).toBeTruthy();
  element!.click();
  await nextTick();
  await flushPromises();
}
async function click(text: string) {
  const button = [...document.querySelectorAll('button')].find(b => b.textContent?.trim() === text);
  expect(button, text).toBeDefined();
  button!.click();
  await nextTick();
  await flushPromises();
}
afterEach(() => { vi.clearAllMocks(); document.body.innerHTML = ''; });

test('select all skips favorites, changing filters clears selection and cancel sends no write', async () => {
  const wrapper = await setup();
  await click('全选');
  expect(document.body.textContent).toContain('已选 1 个');
  expect(document.querySelector('.clip input:not(:disabled):not(:checked)')).toBeTruthy();
  await click('反选');
  expect(document.body.textContent).toContain('已选 0 个');
  await click('反选');
  await click('最大优先');
  await click('最新优先');
  expect(document.body.textContent).toContain('已选 1 个');
  await press('button[aria-label="视频类型"]');
  await press('.options input');
  expect(document.querySelector('.popup')).toBeTruthy();
  window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
  await nextTick();
  expect(document.querySelector('.popup')).toBeNull();
  expect(document.body.textContent).toContain('已选 0 个');
  await click('全选');
  await click('移入回收站 · 1');
  expect(document.body.textContent).toContain('30 天内还原');
  expect(document.body.textContent).not.toContain('favorite.mp4');
  await click('取消');
  expect(invoke).not.toHaveBeenCalledWith('storage_apply', expect.anything());
  await click('移入回收站 · 1');
  await click('确认移入回收站');
  expect(invoke).toHaveBeenCalledWith('storage_apply', { action: 'trash', ids: ['clip'] });
  wrapper.unmount();
});

test('emptying the bin requires a separate irreversible confirmation and only sends bin ids', async () => {
  const wrapper = await setup(true);
  await click('清空回收站');
  expect(document.body.textContent).toContain('无法撤销');
  expect(invoke).not.toHaveBeenCalledWith('storage_apply', expect.anything());
  await click('确认彻底删除');
  expect(invoke).toHaveBeenCalledWith('storage_apply', { action: 'purge', ids: ['bin'] });
  wrapper.unmount();
});

test('multi-select stays open, supports invert, chips, numeric validation and reset', async () => {
  const another = item('another');
  another.refs[0]!.kind = '击杀集锦';
  const wrapper = await setup(false, [...files, another]);
  await press('button[aria-label="视频类型"]');
  await press('input[aria-label="击杀集锦"]');
  expect(document.querySelectorAll('.clip')).toHaveLength(1);
  await press('input[aria-label="死亡集锦"]');
  expect(document.querySelectorAll('.clip')).toHaveLength(3);
  expect(document.querySelectorAll('.chips button[aria-label]')).toHaveLength(2);
  await click('反选');
  expect(document.querySelectorAll('.options input:checked')).toHaveLength(0);
  await click('全选');
  expect(document.querySelectorAll('.options input:checked')).toHaveLength(2);
  document.body.dispatchEvent(new Event('pointerdown'));
  await nextTick();
  expect(document.querySelector('.popup')).toBeNull();
  await press('button[aria-label="移除视频类型筛选 死亡集锦"]');
  expect(document.querySelectorAll('.clip')).toHaveLength(1);
  await click('大小');
  const [min, max] = document.querySelectorAll<HTMLInputElement>('.bounds input');
  min!.value = '5';
  max!.value = '1';
  for (const input of [min, max]) input!.dispatchEvent(new Event('input'));
  await click('应用');
  expect(document.querySelector('[role=alert]')).toBeTruthy();
  max!.value = '';
  max!.dispatchEvent(new Event('input'));
  await click('应用');
  expect(document.querySelectorAll('.clip')).toHaveLength(0);
  await click('重置筛选');
  expect(document.querySelectorAll('.clip')).toHaveLength(3);
  wrapper.unmount();
});

test('stars protect immediately without a confirmation, paging and sorting keep other choices', async () => {
  const many = Array.from({ length: 65 }, (_, i) => item(String(i)));
  const wrapper = await setup(false, [...files, ...many]);
  await click('全选');
  expect(document.body.textContent).toContain('已选 66 个');
  await click('下一页');
  const list = document.querySelector<HTMLElement>('.rows')!;
  list.scrollTop = 50;
  await press('button[aria-label="收藏"]');
  expect(invoke).toHaveBeenCalledWith('storage_apply', { action: 'favorite', ids: ['58'] });
  expect(list.scrollTop).toBe(50);
  expect(document.body.textContent).toContain('已选 65 个');
  expect(document.body.textContent).toContain('已保护 2 个收藏');
  expect(document.querySelectorAll('.clip')).toHaveLength(7);
  await press('nav[aria-label="视频管理"] button:nth-child(2)');
  expect(document.querySelectorAll('.clip')).toHaveLength(2);
  await click('全选');
  expect(document.body.textContent).toContain('移入回收站 · 2');
  await press('button[aria-label="取消收藏"]');
  expect(document.querySelectorAll('.clip')).toHaveLength(1);
  wrapper.unmount();
});

test('a failed star reconciles the inventory and restores a still eligible selection', async () => {
  const wrapper = await setup();
  await click('全选');
  vi.mocked(invoke).mockRejectedValueOnce(new Error('test'));
  await press('button[aria-label="收藏"]');
  expect(document.body.textContent).toContain('收藏未全部保存');
  expect(document.body.textContent).toContain('已选 1 个');
  expect(document.querySelectorAll('.clip input:checked')).toHaveLength(1);
  wrapper.unmount();
});

test('double click preview and maximize preserve selection when returning', async () => {
  const wrapper = await setup();
  await press('button[aria-label="最大化"]');
  await click('全选');
  document.querySelector('.clip')!.dispatchEvent(new MouseEvent('dblclick'));
  await flushPromises();
  expect(document.querySelector('.manager.maximized video')?.getAttribute('src')).toBe('favorite.mp4');
  await press('button[aria-label="关闭"]');
  await press('button[aria-label="还原窗口"]');
  expect(document.body.textContent).toContain('已选 1 个');
  wrapper.unmount();
});

test('whole match skips favorites and explicitly clearing scope survives tab changes', async () => {
  const other = item('another');
  other.refs[0]!.matchId = crypto.randomUUID();
  const wrapper = await setup(false, [...files, other], true);
  expect(document.querySelector('.manager.compact')).toBeTruthy();
  expect(document.querySelectorAll('.clip')).toHaveLength(2);
  expect(document.body.textContent).toContain('已选 1 个');
  expect(document.querySelector('button[aria-label="英雄"]')).toBeNull();
  await click('查看全部视频');
  expect(document.body.textContent).toContain('已选 0 个');
  await press('nav[aria-label="视频管理"] button:nth-child(2)');
  await press('nav[aria-label="视频管理"] button:first-child');
  expect(document.querySelectorAll('.clip')).toHaveLength(3);
  await press('button[aria-label="成就"]');
  await press('input[aria-label="MVP"]');
  expect(document.querySelectorAll('.clip')).toHaveLength(2);
  wrapper.unmount();
});

test.each(['skip', 'include'])('manual favorite selection requires an extra decision: %s', async choice => {
  const wrapper = await setup();
  await click('全选');
  await press('.clip input:not(:checked)');
  await click('移入回收站 · 2');
  await click('确认移入回收站');
  expect(document.body.textContent).toContain('包含 1 个收藏视频');
  expect(invoke).not.toHaveBeenCalledWith('storage_apply', expect.anything());
  await click(choice === 'skip' ? '跳过收藏' : '全部移入回收站');
  expect(invoke).toHaveBeenCalledWith('storage_apply', choice === 'skip'
    ? { action: 'trash', ids: ['clip'] }
    : { action: 'trash', ids: ['favorite', 'clip'], confirmedFavorites: ['favorite'] });
  wrapper.unmount();
});

test('undo restores only returned bin ids even when the move partially fails', async () => {
  const wrapper = await setup();
  await click('全选');
  await click('移入回收站 · 1');
  const movedIds = [crypto.randomUUID()];
  vi.mocked(invoke).mockResolvedValueOnce({ done: 1, movedIds, bytes: 1, failures: ['test'], cancelled: false });
  await click('确认移入回收站');
  await click('撤销');
  expect(invoke).toHaveBeenCalledWith('storage_apply', { action: 'restore', ids: movedIds });
  expect(useStorageStore().undoBatch).toBeNull();
  wrapper.unmount();
});

test('undo expires after eight seconds', async () => {
  vi.useFakeTimers();
  try {
    setActivePinia(createPinia());
    const store = useStorageStore();
    store.offerUndo([crypto.randomUUID()], 'test');
    vi.advanceTimersByTime(7999);
    expect(store.undoBatch).toBeTruthy();
    vi.advanceTimersByTime(1);
    expect(store.undoBatch).toBeNull();
  } finally { vi.useRealTimers(); }
});

test('note search narrows the selection without protecting unstarred videos', async () => {
  const wrapper = await setup(false, [item('other'), { ...item('noted'), note: '翻盘' }]);
  await press('.only-noted input');
  expect(document.querySelectorAll('.clip')).toHaveLength(1);
  await press('.only-noted input');
  const input = document.querySelector<HTMLInputElement>('.clip-search')!;
  input.value = '翻盘';
  input.dispatchEvent(new Event('input'));
  await click('全选');
  expect(document.querySelectorAll('.clip')).toHaveLength(1);
  expect(document.body.textContent).toContain('已选 1 个');
  document.querySelector('.clip')!.dispatchEvent(new MouseEvent('contextmenu'));
  await nextTick();
  await click('编辑备注');
  expect(useStorageStore().editing?.item.note).toBe('翻盘');
  wrapper.unmount();
});

test('preview shortcuts step through visible videos and never move a file', async () => {
  const wrapper = await setup();
  const pause = vi.spyOn(HTMLMediaElement.prototype, 'pause').mockImplementation(() => {});
  const play = vi.spyOn(HTMLMediaElement.prototype, 'play').mockResolvedValue();
  async function key(key: string) {
    window.dispatchEvent(new KeyboardEvent('keydown', { key }));
    await flushPromises();
  }
  await press('button[aria-label="预览"]');
  await key('ArrowDown');
  expect(document.querySelector('video')?.getAttribute('src')).toBe('clip.mp4');
  await key('ArrowRight');
  expect(document.querySelector('video')?.currentTime).toBe(5);
  await key('ArrowLeft');
  expect(document.querySelector('video')?.currentTime).toBe(0);
  await key(' ');
  expect(play).toHaveBeenCalled();
  await key('f');
  expect(invoke).toHaveBeenCalledWith('storage_apply', { action: 'favorite', ids: ['clip'] });
  await key('ArrowUp');
  expect(document.querySelector('video')?.getAttribute('src')).toBe('favorite.mp4');
  await key('Escape');
  expect(document.querySelector('video')).toBeNull();
  pause.mockRestore();
  play.mockRestore();
  wrapper.unmount();
});

test('note editor validates length, keeps drafts on failure, and shares saved text with search', async () => {
  const wrapper = await setup();
  await press('button[aria-label="添加备注"]');
  const storage = useStorageStore();
  const editor = mount(NoteEditor, { attachTo: document.body });
  await flushPromises();
  const textarea = document.querySelector('textarea')!;
  textarea.value = '字'.repeat(501);
  textarea.dispatchEvent(new Event('input'));
  await nextTick();
  expect(document.querySelector<HTMLButtonElement>('.video-note-backdrop .primary')!.disabled).toBe(true);
  textarea.value = ' 我的一局 ';
  textarea.dispatchEvent(new Event('input'));
  await nextTick();
  vi.mocked(invoke).mockRejectedValueOnce(new Error('test'));
  await click('保存');
  expect(document.body.textContent).toContain('未保存');
  await click('保存');
  expect(invoke).toHaveBeenCalledWith('storage_note', { id: 'favorite', note: '我的一局', path: 'favorite.mp4' });
  expect(storage.marks.get('favorite.mp4')?.note).toBe('我的一局');
  expect(storage.editing).toBeNull();
  editor.unmount();
  wrapper.unmount();
});

test('note editor closes on global Escape even when focus leaves the dialog', async () => {
  const wrapper = await setup();
  await press('button[aria-label="添加备注"]');
  const storage = useStorageStore();
  const editor = mount(NoteEditor, { attachTo: document.body });
  await flushPromises();
  (document.activeElement as HTMLElement | null)?.blur?.();
  window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
  await nextTick();
  expect(storage.editing).toBeNull();
  expect(storage.request).toBeTruthy();
  editor.unmount();
  wrapper.unmount();
});

test('home star feedback is immediate, rolls back on failure and notes use single-path commands', async () => {
  const wrapper = await setup();
  const storage = useStorageStore();
  vi.mocked(invoke).mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
    if (cmd === 'storage_toggle_favorite') {
      if (args?.path === 'clip.mp4' && args?.favorite === true) {
        return { ...item('clip'), favorite: true };
      }
      throw '文件被占用';
    }
    if (cmd === 'storage_item_by_path') {
      if (args?.path === 'clip.mp4') return item('clip');
      throw '文件已变化，请刷新后重试';
    }
    return { items: files, days: 30 };
  });
  vi.mocked(invoke).mockRejectedValueOnce('录像仍在生成');
  const failure = storage.homeAction('clip.mp4', 'star');
  expect(storage.pendingStar?.active).toBe(true);
  await failure;
  expect(storage.pendingStar).toBeNull();
  expect(storage.marks.get('clip.mp4')).toBeUndefined();

  await storage.homeAction('clip.mp4', 'star');
  expect(invoke).toHaveBeenCalledWith('storage_toggle_favorite', { path: 'clip.mp4', favorite: true });
  expect(storage.marks.get('clip.mp4')?.favorite).toBe(true);

  await storage.homeAction('clip.mp4', 'note');
  expect(invoke).toHaveBeenCalledWith('storage_item_by_path', { path: 'clip.mp4' });
  expect(storage.editing?.item.id).toBe('clip');
  storage.editing = null;

  await storage.homeAction('unknown.mp4', 'note');
  expect(storage.editing).toBeNull();
  wrapper.unmount();
});

test('duplicate tab scans exact copies, keeps one copy, warns on full selection and moves via bin confirmation', async () => {
  const dupKeep = item('dup-keep', true);
  const dupCopy = item('dup-copy', false);
  const dupFavCopy = item('dup-fav-copy', true);
  const all = [dupKeep, dupCopy, dupFavCopy];
  const wrapper = await setup(false, all);
  vi.mocked(invoke).mockImplementation(async (cmd: string) => {
    if (cmd === 'storage_scan_duplicates') {
      return {
        groups: [{ hash: 'sha-1', bytes: 500, reclaimableBytes: 1000, items: [dupKeep, dupCopy, dupFavCopy] }],
        scannedFiles: 3,
        hashedFiles: 3,
        skippedFiles: 0,
        duplicateFiles: 2,
        reclaimableBytes: 1000,
        cancelled: false,
      };
    }
    if (cmd === 'storage_apply') return { done: 1, movedIds: ['bin-1'], bytes: 500, failures: [], cancelled: false };
    if (cmd === 'storage_inventory') return { items: [dupKeep, dupFavCopy], days: 30 };
    return { accounts: [], matches: [], dir: '', totalErrors: 0 };
  });

  await press('nav[aria-label="视频管理"] button:nth-child(3)');
  await click('开始检测重复视频');
  expect(invoke).toHaveBeenCalledWith('storage_scan_duplicates');
  expect(document.body.textContent).toContain('建议保留');
  expect(document.body.textContent).toContain('已选 1 个副本');
  expect(document.body.textContent).toContain('已保护 2 个收藏');

  // 手动全选该组全部 3 项，应出现未保留副本告警
  for (const box of document.querySelectorAll<HTMLInputElement>('.dup-row input:not(:checked)')) {
    box.click();
    await nextTick();
  }
  expect(document.body.textContent).toContain('该组未保留副本');
  expect(document.body.textContent).toContain('有 1 组未保留副本');

  // 点按建议勾选副本后恢复仅勾选非收藏副本 dupCopy
  await click('按建议勾选副本');
  expect(document.body.textContent).toContain('已选 1 个副本');
  await click('移入回收站 · 1');
  expect(document.body.textContent).toContain('dup-copy.mp4');
  await click('确认移入回收站');
  expect(invoke).toHaveBeenCalledWith('storage_apply', { action: 'trash', ids: ['dup-copy'] });
  wrapper.unmount();
});

test('app shortcuts close NoteEditor before StorageManager and block background refresh/settings', async () => {
  const { defineComponent } = await import('vue');
  const { useAppShortcuts } = await import('../src/composables/useAppShortcuts.ts');
  const { useSettingsStore } = await import('../src/stores/settings.ts');
  const wrapper = await setup();
  const storage = useStorageStore();
  const settings = useSettingsStore();
  const Host = defineComponent({
    setup() {
      useAppShortcuts();
      return () => null;
    },
  });
  const host = mount(Host, { attachTo: document.body });

  // 在视频管理打开时按 Ctrl+, / F5 不应穿透打开设置或触发背后扫描
  document.dispatchEvent(new KeyboardEvent('keydown', { key: ',', ctrlKey: true, bubbles: true }));
  document.dispatchEvent(new KeyboardEvent('keydown', { key: 'F5', bubbles: true }));
  await flushPromises();
  expect(settings.isOpen).toBe(false);
  expect(invoke).not.toHaveBeenCalledWith('scrape_library', expect.anything());

  // 打开备注弹窗后，第一次 Ctrl+W 仅关闭备注，第二次 Ctrl+W 关闭视频管理
  await press('button[aria-label="添加备注"]');
  const editor = mount(NoteEditor, { attachTo: document.body });
  await flushPromises();
  document.dispatchEvent(new KeyboardEvent('keydown', { key: 'w', ctrlKey: true, bubbles: true }));
  await nextTick();
  expect(storage.editing).toBeNull();
  expect(storage.request).toBeTruthy();

  editor.unmount();
  document.dispatchEvent(new KeyboardEvent('keydown', { key: 'w', ctrlKey: true, bubbles: true }));
  await nextTick();
  expect(storage.request).toBeNull();

  host.unmount();
  wrapper.unmount();
});

test('duplicate tab handles 20+ groups with collapse and per-group selection', async () => {
  const groups = Array.from({ length: 20 }, (_, i) => ({
    hash: `h-${i}`,
    bytes: 500,
    reclaimableBytes: 500,
    items: [item(`g${i}-keep`, false), item(`g${i}-copy`, false)],
  }));
  const all = groups.flatMap(g => g.items);
  const wrapper = await setup(false, all);
  vi.mocked(invoke).mockImplementation(async (cmd: string) => {
    if (cmd === 'storage_scan_duplicates') {
      return {
        groups,
        scannedFiles: all.length,
        hashedFiles: all.length,
        skippedFiles: 0,
        duplicateFiles: 20,
        reclaimableBytes: 10000,
        cancelled: false,
      };
    }
    if (cmd === 'storage_inventory') return { items: all, days: 30 };
    return { accounts: [], matches: [], dir: '', totalErrors: 0 };
  });

  await press('nav[aria-label="视频管理"] button:nth-child(3)');
  await click('开始检测重复视频');
  expect(document.querySelectorAll('.dup-group')).toHaveLength(20);
  expect(document.body.textContent).toContain('已选 20 个副本');

  // 折叠第 1 组后，该组内行收起，其余 19 组仍展开
  await press('button[aria-label="折叠第 1 组"]');
  expect(document.querySelectorAll('.dup-row')).toHaveLength(38);
  await press('button[aria-label="展开第 1 组"]');
  expect(document.querySelectorAll('.dup-row')).toHaveLength(40);

  // 点击“仅选本组副本”仅保留该组 1 个建议清理副本
  const firstGroupPick = document.querySelector<HTMLButtonElement>('.dup-group .group-pick')!;
  firstGroupPick.click();
  await nextTick();
  expect(document.body.textContent).toContain('已选 1 个副本');
  wrapper.unmount();
});

test('match favorite cascades videos, unfavorite prompts when videos are starred, and match note saves', async () => {
  const { default: MatchUnfavoriteDialog } = await import('../src/components/storage/MatchUnfavoriteDialog.vue');
  const pinia = createPinia();
  setActivePinia(pinia);
  const storage = useStorageStore();
  const sampleMatch = {
    openID: account,
    matches_id: matchId,
    matches_time: Date.now(),
    mode: 'competitive',
    stats: { rounds_won: 13, rounds_lost: 7 },
    map: { map_name: '日落之城' },
    agent: { agent_name: 'Jett' },
    videos: [
      { video_id: 'v1', video_src: 'v1.mp4', video_type: '击杀集锦' },
      { video_id: 'v2', video_src: 'v2.mp4', video_type: '五杀时刻' },
    ],
  } as unknown as MatchRecord;

  vi.mocked(invoke).mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
    if (cmd === 'storage_match_note') {
      return { openid: account, matchId, favorite: false, note: String(args?.note ?? '') };
    }
    if (cmd === 'storage_match_favorite') {
      const favorite = Boolean(args?.favorite);
      const cascade = Boolean(args?.cascadeVideos);
      return {
        mark: { openid: account, matchId, favorite, note: '五排局' },
        videosUpdated: cascade ? 2 : 0,
        videosSkipped: 0,
        updatedPaths: cascade ? ['v1.mp4', 'v2.mp4'] : [],
      };
    }
    if (cmd === 'storage_marks') return { 'v1.mp4': { favorite: true }, 'v2.mp4': { favorite: true } };
    if (cmd === 'storage_match_marks') return [];
    return [];
  });

  // 1. 编辑并保存对局备注
  storage.openMatchNote(sampleMatch);
  const noteEditor = mount(NoteEditor, { global: { plugins: [pinia] }, attachTo: document.body });
  await flushPromises();
  const textarea = document.querySelector<HTMLTextAreaElement>('textarea')!;
  textarea.value = ' 五排局 ';
  textarea.dispatchEvent(new Event('input'));
  await nextTick();
  await click('保存');
  expect(invoke).toHaveBeenCalledWith('storage_match_note', { openid: account, matchId, note: '五排局' });
  expect(storage.matchMarkOf(sampleMatch)?.note).toBe('五排局');
  noteEditor.unmount();

  // 2. 收藏对局：连带自动收藏局内视频
  await storage.toggleMatchFavorite(sampleMatch);
  expect(invoke).toHaveBeenCalledWith('storage_match_favorite', {
    openid: account, matchId, favorite: true, cascadeVideos: true,
  });
  expect(storage.matchMarkOf(sampleMatch)?.favorite).toBe(true);
  expect(storage.marks.get('v1.mp4')?.favorite).toBe(true);

  // 3. 取消对局收藏时，因为局内有已收藏视频，应弹出轻确认弹窗
  await storage.toggleMatchFavorite(sampleMatch);
  expect(storage.unfavoriteMatchPrompt?.starredCount).toBe(2);
  const unfavDialog = mount(MatchUnfavoriteDialog, { global: { plugins: [pinia] }, attachTo: document.body });
  await flushPromises();
  expect(document.body.textContent).toContain('一并取消局内视频收藏');
  await click('仅取消对局收藏');
  expect(invoke).toHaveBeenCalledWith('storage_match_favorite', {
    openid: account, matchId, favorite: false, cascadeVideos: false,
  });
  expect(storage.matchMarkOf(sampleMatch)?.favorite).toBe(false);
  expect(storage.marks.get('v1.mp4')?.favorite).toBe(true);
  unfavDialog.unmount();
});
