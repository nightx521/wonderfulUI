import { afterEach, expect, test, vi } from 'vitest';
import { flushPromises, mount } from '@vue/test-utils';
import { createPinia, setActivePinia } from 'pinia';
import { nextTick } from 'vue';
import type { MatchRecord } from '@wonderful-ui/parser';
import { useAccountStore } from '../src/stores/account.ts';
import { matchKey } from '../src/utils/storage.ts';
import { useStorageStore } from '../src/stores/storage.ts';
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
    id, name: id + '.mp4', favorite, deletedAt, expiresAt: deletedAt + 7 * 86400000, bytes: 500,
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
  expect(document.querySelector('.clip input:disabled')).toBeTruthy();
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
  expect(document.body.textContent).not.toContain('移入回收站');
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
  expect(document.querySelectorAll('.clip input:disabled')).toHaveLength(1);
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
