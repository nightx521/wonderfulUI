<script setup lang="ts">
import { computed, ref } from 'vue';
import StarButton from './StarButton.vue';
import WIcon from '../common/WIcon.vue';
import { convertFileSrc } from '../../tauri-adapter.ts';
import { fmtBytes } from '../../utils/library-stats.ts';
import { durationText, expiryText, type StorageRow } from '../../utils/storage.ts';

const props = defineProps<{
  row: StorageRow;
  account: string;
  date: string;
  checked: boolean;
  selectable: boolean;
  single: boolean;
  saving: boolean;
  now: number;
}>();
const emit = defineEmits<{ select: []; star: []; preview: []; restore: []; edit: []; menu: [e: MouseEvent] }>();
const item = computed(() => props.row.item);
const facts = computed(() => props.row.facts[0]!);
const broken = ref('');
const dateTime = (n: number) => new Date(n).toLocaleString('zh-CN', { hour12: false });
const description = computed(() => [facts.value.kind, props.account, props.date, durationText(facts.value.duration)].join(' · '));
</script>

<template>
  <div class="clip" :class="{ checked }" @contextmenu.prevent="emit('menu', $event)" @dblclick="!item.problem && emit('preview')">
    <input type="checkbox" :checked="checked" :disabled="!selectable"
      :aria-label="'选择 ' + description" :title="!item.deletedAt && item.favorite ? '收藏视频需手动选择' : undefined"
      @change="emit('select')" @dblclick.stop>
    <div class="cover">
      <img v-if="row.poster && row.poster !== broken" :src="convertFileSrc(row.poster)" loading="lazy"
        alt="" @error="broken = row.poster">
      <WIcon v-else icon="ph:film-strip" :size="20" />
      <span>{{ durationText(facts.duration) }}</span>
    </div>
    <div class="summary" :title="item.name">
      <div class="title">
        <strong>{{ facts.kind }}</strong>
        <WIcon v-if="item.deletedAt && item.favorite" class="gold" icon="ph:star-fill" :size="13" title="原为收藏" />
        <span v-if="!single && facts.achievement !== 'other'" class="gold">{{ facts.achievement.toUpperCase() }}</span>
        <span v-if="item.refs.length > 1" class="gold">共用 × {{ item.refs.length }}</span>
      </div>
      <span v-if="!single">{{ facts.hero }} · {{ facts.map }}</span>
      <button v-if="item.note" class="note" :title="item.note" @dblclick.stop @click="emit('edit')">
        <WIcon icon="ph:file-text" :size="12" /><span>{{ item.note }}</span>
      </button>
    </div>
    <div v-if="!single" class="context">
      <span>{{ account }}</span>
      <time>{{ date }}</time>
    </div>
    <span v-if="!single && !item.deletedAt" class="outcome" :class="facts.result">
      {{ { win: '胜利', loss: '失败', draw: '平局', unknown: '—' }[facts.result] }}
    </span>
    <span v-if="item.deletedAt" class="gold" :title="'移入 ' + dateTime(item.deletedAt) + ' · 到期 ' + dateTime(item.expiresAt)">
      {{ expiryText(item.expiresAt, now) }}
    </span>
    <span class="size">{{ item.bytes ? fmtBytes(item.bytes) : '—' }}</span>
    <span v-if="item.problem" class="problem" :title="item.problem">{{ item.problem }}</span>
    <div v-else class="actions" @dblclick.stop>
      <button type="button" :title="item.note ? '编辑备注' : '添加备注'" :aria-label="item.note ? '编辑备注' : '添加备注'" @click="emit('edit')">
        <WIcon icon="ph:pencil-simple" :size="16" />
      </button>
      <button type="button" aria-label="预览" title="预览 · 也可双击视频行" @click="emit('preview')">
        <WIcon icon="ph:play" :size="18" />
      </button>
      <button v-if="item.deletedAt" type="button" @click="emit('restore')">还原</button>
      <StarButton v-else :active="item.favorite" :disabled="saving" @click="emit('star')" />
    </div>
  </div>
</template>

<style scoped>
.clip {
  display: flex; gap: 16px; align-items: center; min-height: 66px; padding: 8px 20px;
  border-bottom: 1px solid var(--border-soft); font-size: 12px; color: var(--ink-2);
}
.clip:hover { background: var(--surface-2); }
.clip.checked { background: color-mix(in oklch, var(--accent-soft) 52%, var(--surface)); }
input { width: 16px; height: 16px; margin: 0; accent-color: var(--accent); cursor: pointer; flex-shrink: 0; }
input:disabled { opacity: .4; cursor: not-allowed; }
.cover {
  position: relative; width: 88px; height: 50px; display: grid; place-items: center; flex-shrink: 0;
  background: var(--surface-3); border-radius: 5px; overflow: hidden; color: var(--ink-3);
}
.cover img { width: 100%; height: 100%; position: absolute; object-fit: cover; }
.cover span { position: absolute; bottom: 3px; right: 3px; background: #000c; color: white; padding: 1px 4px; border-radius: 3px; font: 11px var(--font-mono); }
.summary, .context { display: grid; min-width: 0; gap: 4px; flex: 1; }
.title { display: flex; gap: 8px; align-items: center; }
strong, .summary > span, .context span, time, .problem { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
strong { font-size: 14px; font-weight: var(--w-semibold); color: var(--ink); }
.gold, .problem, button[aria-pressed="true"] { color: var(--warn); }
.gold { white-space: nowrap; }
.outcome { width: 42px; text-align: center; }
.win { color: var(--win); }
.loss { color: var(--loss); }
.size, time { font: 12px var(--font-mono); }
.size { width: 80px; text-align: right; color: var(--ink); }
.note { display: flex; gap: 5px; min-width: 0; height: auto; justify-self: start; max-width: 100%; text-align: left; color: var(--warn); }
.note span { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.summary { grid-template-columns: minmax(0, 1fr); }
.actions, .problem { width: 114px; flex-shrink: 0; }
.actions { display: flex; justify-content: flex-end; gap: 6px; }
button { display: grid; place-items: center; height: 34px; min-width: 34px; border-radius: 5px; color: var(--ink-2); cursor: pointer; font-size: 12px; }
button:hover { background: var(--surface-3); color: var(--ink); }
button:disabled { cursor: progress; }
button:focus-visible, input:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; }
</style>
