<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue';
import { autoUpdate, computePosition, flip, offset, shift, size } from '@floating-ui/dom';
import WIcon from '../common/WIcon.vue';
import {
  facets, facetKeys, ranges, rangeKeys, sortLabels, dateInput, parseRange, rangeLabel,
  optionLabel, emptyFilter, facetOptions,
  type Facet, type Order, type RangeKey, type StorageFilter, type StorageRow,
} from '../../utils/storage.ts';

const props = defineProps<{
  rows: StorageRow[];
  accounts: Map<string, string>;
  bin: boolean;
  single: boolean;
}>();
const filters = defineModel<StorageFilter>('filters', { required: true });
const order = defineModel<Order>('order', { required: true });
type Menu = Facet | RangeKey | 'order';
const open = ref<Menu | null>(null);
const panel = ref<HTMLElement | null>(null);
const search = ref('');
const draft = ref(['', '']);
const invalid = ref(false);
let anchor: HTMLElement | null = null;
const facet = computed(() => facetKeys.find(k => k === open.value));
const range = computed(() => rangeKeys.find(k => k === open.value));
const options = computed(() => facet.value
  ? facetOptions(props.rows, filters.value, facet.value, props.accounts) : []);
const choices = computed(() => options.value.filter(o => o.label.toLowerCase().includes(search.value.trim().toLowerCase())));
const active = computed(() => facetKeys.some(k => filters.value[k].length)
  || rangeKeys.some(k => filters.value[k].some(n => n !== null)));
const units = { size: 'MB', duration: '秒', date: '本地日期' };
const orders = computed(() => (Object.keys(sortLabels) as Order[]).filter(k => props.bin || k !== 'expiry'));

function dismiss(restore = true) {
  if (!open.value) return false;
  open.value = null;
  if (restore) anchor?.focus({ preventScroll: true });
  return true;
}
defineExpose({ dismiss });

function toggle(key: Menu, event: MouseEvent) {
  if (open.value === key) { dismiss(); return; }
  anchor = event.currentTarget as HTMLElement;
  search.value = '';
  invalid.value = false;
  open.value = key;
  if (range.value) {
    draft.value = filters.value[range.value].map(v => v === null ? '' : key === 'date' ? dateInput(v) : String(v));
  }
}

watch(open, async (key, _, onCleanup) => {
  const target = anchor;
  if (!key || !target) return;
  let stop: (() => void) | undefined;
  let closed = false;
  onCleanup(() => { closed = true; stop?.(); });
  await nextTick();
  const el = panel.value;
  if (!el || closed) return;
  stop = autoUpdate(target, el, async () => {
    const { x, y } = await computePosition(target, el, {
      strategy: 'fixed', placement: key === 'order' ? 'bottom-end' : 'bottom-start',
      middleware: [offset(6), flip(), shift({ padding: 12 }),
        size({ padding: 12, apply({ availableHeight }) { el.style.maxHeight = Math.min(385, availableHeight) + 'px'; } })],
    });
    if (!closed) Object.assign(el.style, { left: x + 'px', top: y + 'px', visibility: 'visible' });
  });
  requestAnimationFrame(() => {
    if (!closed) (el.querySelector<HTMLElement>('input[type=search], .bounds input') ?? el).focus({ preventScroll: true });
  });
}, { flush: 'post' });

function outside(e: Event) {
  const target = e.target as Node;
  if (!panel.value?.contains(target) && !anchor?.contains(target)) dismiss(false);
}
onMounted(() => {
  document.addEventListener('pointerdown', outside, true);
  document.addEventListener('focusin', outside, true);
});
onUnmounted(() => {
  document.removeEventListener('pointerdown', outside, true);
  document.removeEventListener('focusin', outside, true);
});

function setChoice(key: Facet, value: string) {
  const selected = filters.value[key];
  filters.value[key] = selected.includes(value) ? selected.filter(v => v !== value) : [...selected, value];
}
function choose(key: Facet, invert: boolean) {
  const selected = new Set(filters.value[key]);
  for (const { value } of choices.value) {
    if (invert && selected.has(value)) selected.delete(value);
    else selected.add(value);
  }
  filters.value[key] = [...selected];
}
function applyRange(key: RangeKey) {
  const pair = parseRange(key, draft.value);
  if (!pair) { invalid.value = true; return; }
  filters.value[key] = pair;
  dismiss();
}
</script>

<template>
  <div class="filters">
    <button v-for="k in (single ? ['kind'] as Facet[] : facetKeys)" :key="k" class="trigger"
      :aria-label="facets[k]" :aria-expanded="open === k" :class="{ applied: filters[k].length }"
      @click="toggle(k, $event)">
      {{ facets[k] }}<b v-if="filters[k].length">{{ filters[k].length }}</b><WIcon icon="ph:caret-down" :size="12" />
    </button>
    <button v-for="k in rangeKeys.filter(r => !single || r !== 'date')" :key="k" class="trigger"
      :aria-expanded="open === k" :class="{ applied: filters[k].some(v => v !== null) }" @click="toggle(k, $event)">
      {{ ranges[k] }}<WIcon icon="ph:caret-down" :size="12" />
    </button>
    <button class="trigger sort" :aria-label="'排序，' + sortLabels[order]" :aria-expanded="open === 'order'" @click="toggle('order', $event)">
      <WIcon icon="ph:sort-ascending" />{{ sortLabels[order] }}<WIcon icon="ph:caret-down" :size="12" />
    </button>
    <div v-if="open" :key="open" ref="panel" class="popup" tabindex="-1" role="group"
      :aria-label="facet ? facets[facet] : range ? ranges[range] : '排序方式'">
      <template v-if="facet">
        <input v-if="facet === 'hero'" v-model="search" type="search" aria-label="搜索英雄" placeholder="搜索英雄">
        <div class="controls">
          <button @click="choose(facet, false)">全选</button>
          <button @click="choose(facet, true)">反选</button>
          <button @click="filters[facet] = []">清空</button>
          <span>已选 {{ filters[facet].length }} 项</span>
        </div>
        <div class="options">
          <label v-for="o in choices" :key="o.value" :class="{ picked: filters[facet].includes(o.value) }">
            <input type="checkbox" :aria-label="o.label" :checked="filters[facet].includes(o.value)" @change="setChoice(facet, o.value)">
            <span :title="o.label">{{ o.label }}</span><small>{{ o.count }}</small>
          </label>
          <p v-if="!choices.length">没有匹配项</p>
        </div>
      </template>
      <form v-else-if="range" class="bounds" @submit.prevent="applyRange(range)">
        <strong>{{ ranges[range] }}范围 · {{ units[range] }}</strong>
        <label v-for="(name, i) in range === 'date' ? ['开始', '结束'] : ['最小', '最大']" :key="name">
          {{ name }}
          <input :type="range === 'date' ? 'date' : 'number'" :min="range === 'date' ? undefined : 0" step="any" placeholder="不限"
            :value="draft[i]" @input="draft[i] = ($event.target as HTMLInputElement).value; invalid = false">
        </label>
        <span v-if="invalid" role="alert">请检查范围，起点不能大于终点</span>
        <div class="controls">
          <button type="button" @click="filters[range] = [null, null]; dismiss()">清空</button>
          <button type="submit" class="apply">应用</button>
        </div>
      </form>
      <template v-else>
        <button v-for="k in orders" :key="k" class="order" :aria-pressed="order === k" @click="order = k; dismiss()">
          {{ sortLabels[k] }}<WIcon v-if="order === k" icon="ph:check" />
        </button>
      </template>
    </div>
  </div>
  <div v-if="active" class="chips">
    <div>
      <template v-for="k in facetKeys" :key="k">
        <button v-for="v in filters[k]" :key="v" :aria-label="'移除' + facets[k] + '筛选 ' + optionLabel(k, v, accounts)"
          @click="setChoice(k, v)">{{ optionLabel(k, v, accounts) }} <WIcon icon="ph:x" :size="12" /></button>
      </template>
      <template v-for="k in rangeKeys" :key="k">
        <button v-if="filters[k].some(v => v !== null)" :aria-label="'移除' + rangeLabel(k, filters[k]) + '筛选'"
          @click="filters[k] = [null, null]">
          {{ rangeLabel(k, filters[k]) }} <WIcon icon="ph:x" :size="12" />
        </button>
      </template>
    </div>
    <button @click="filters = emptyFilter()">重置筛选</button>
  </div>
</template>

<style scoped>
.filters, .chips, .chips > div, button, label, .controls { display: flex; align-items: center; gap: 6px; }
.filters, .chips { padding: 12px 20px 0; flex-wrap: wrap; }
button, label { font: inherit; color: var(--ink-2); border-radius: var(--radius); cursor: pointer; }
button { padding: 5px 8px; white-space: nowrap; background: transparent; }
button:hover, label:hover { background: var(--surface-3); color: var(--ink); }
.trigger { border: 1px solid var(--border); background: var(--surface-2); min-height: 32px; }
.trigger:hover { border-color: var(--ink-4); }
.trigger[aria-expanded="true"], .trigger.applied { border-color: var(--accent); color: var(--ink); }
b { font: 12px var(--font-mono); color: var(--accent-hi); }
.sort { margin-left: auto; }
.popup {
  position: fixed; z-index: 2; top: 0; left: 0; visibility: hidden; width: 248px;
  padding: 6px; border-radius: 8px; border: 1px solid var(--border); background: var(--surface-2);
  display: flex; flex-direction: column; box-shadow: 0 10px 36px #0009; overflow: auto; color-scheme: dark;
}
.popup:focus { outline: none; }
.popup:has(.order) { width: 145px; }
.controls { padding: 2px 0 6px; border-bottom: 1px solid var(--border); font-size: 12px; gap: 0; }
.controls span, small, .order .w-icon { margin-left: auto; color: var(--ink-2); }
.controls span { margin-right: 6px; }
small { font: 12px var(--font-mono); }
.options { overflow: auto; padding-top: 4px; }
.options label, .order { padding: 7px 10px; gap: 9px; }
.options label span { white-space: nowrap; text-overflow: ellipsis; overflow: hidden; }
.picked, .order[aria-pressed="true"] { color: var(--ink); background: var(--accent-soft); }
input { margin: 0; font: inherit; }
input[type=checkbox] { width: 15px; height: 15px; flex-shrink: 0; accent-color: var(--accent); }
input:not([type=checkbox]) { min-width: 0; color: var(--ink); background: var(--bg); padding: 7px; border-radius: var(--radius); border: 1px solid var(--border); }
input[type=search] { margin: 4px 4px 8px; }
.bounds { display: grid; gap: 12px; padding: 8px; }
.bounds input { flex: 1; }
.bounds .controls { border: none; padding: 0; justify-content: space-between; }
.apply { background: var(--accent); color: var(--accent-ink); }
[role=alert] { color: var(--warn); font-size: 12px; }
.chips { gap: 10px; padding-top: 8px; font-size: 12px; flex-wrap: nowrap; }
.chips > div { flex-wrap: wrap; overflow: auto; max-height: 60px; }
.chips > div button { background: var(--accent-soft); color: var(--ink); }
.chips > div button:hover { box-shadow: inset 0 0 0 1px var(--accent); }
button:focus-visible, input:focus-visible { outline: 2px solid var(--focus); outline-offset: 1px; }
@media(max-width: 1080px) { .trigger { gap: 4px; padding-inline: 6px; font-size: 12px; } }
</style>
