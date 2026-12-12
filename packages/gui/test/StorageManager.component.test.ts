import { afterEach, expect, test, vi } from 'vitest';
import { flushPromises, mount } from '@vue/test-utils';
import { createPinia, setActivePinia } from 'pinia';
import { nextTick } from 'vue';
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
async function setup(bin = false) {
  const pinia = createPinia();
  setActivePinia(pinia);
  useStorageStore().open({ tab: bin ? 'bin' : 'library' });
  vi.mocked(invoke).mockImplementation(async (cmd: string) => {
    if (cmd === 'storage_inventory') return { items: files, days: 30 };
    if (cmd === 'storage_apply') return { done: 1, bytes: 500, failures: [], cancelled: false };
    return { accounts: [], matches: [], dir: '', totalErrors: 0 };
  });
  const wrapper = mount(StorageManager, { global: { plugins: [pinia] }, attachTo: document.body });
  await flushPromises();
  return wrapper;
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
  expect(document.body.textContent).toContain('已选 2 个');
  const select = document.querySelector<HTMLSelectElement>('select[aria-label="视频类型"]')!;
  select.selectedIndex = 1;
  select.dispatchEvent(new Event('change'));
  await nextTick();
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
