<template>
  <div v-if="visible" class="event-list-modal-backdrop" @click="close">
    <div
      ref="eventDialogRef"
      class="event-list-modal"
      role="dialog"
      aria-modal="true"
      aria-labelledby="event-list-title"
      tabindex="-1"
      @click.stop
      @keydown.tab="onDialogTab"
    >
      <button class="ctrl-btn event-list-modal-close" aria-label="关闭" @click.stop="close">
        <WIcon icon="ph:x" :size="16" />
      </button>
      <div class="event-list-modal-header">
        <h2 id="event-list-title" class="event-list-modal-title">本局事件</h2>
        <div class="event-list-modal-sub">
          <span>{{ matchLabel }}</span>
          <template v-if="kills !== undefined && deaths !== undefined">
            <span class="event-list-meta-sep">·</span>
            <span class="event-list-meta-kill">击杀 {{ kills }}</span>
            <span class="event-list-meta-sep">·</span>
            <span class="event-list-meta-death">阵亡 {{ deaths }}</span>
          </template>
        </div>
        <select v-model="sortOrder" class="event-sort" aria-label="事件时间排序">
          <option value="asc">时间正序</option>
          <option value="desc">时间倒序</option>
        </select>
      </div>
      <div class="event-list-scroll">
        <div class="event-list-row event-list-row-head">
          <span class="event-list-col-time">对局时间</span>
          <span class="event-list-col-type" />
          <span class="event-list-col-player">玩家</span>
          <span class="event-list-col-weapon">武器</span>
          <span class="event-list-col-extra" />
        </div>
        <EventRow
          v-for="row in orderedEvents"
          :key="row.key"
          :event="row.event"
          :display-time-ms="row.elapsed"
          @play="onPlayEvent"
        />
      </div>
      <div class="event-list-modal-footer">
        <WIcon icon="ph:play" :size="12" />
        <span>点击行跳播 · 列表留在背后，关闭播放器后可继续查看</span>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, ref, onMounted, onUnmounted } from 'vue';
import WIcon from '../common/WIcon.vue';
import EventRow from './EventRow.vue';
import type { NormalizedMatchEvent } from '../../utils/match-events.ts';
import type { VideoItem } from '@wonderful-ui/parser';
import { ownsTopModalLayer } from '../../utils/modal-layer.ts';
import { useDialogFocus } from '../../utils/dialog-focus.ts';
import { eventExtObject, parseAclLocalTime, stringField } from '../../utils/event-state-machine.ts';

const props = defineProps<{
  events: NormalizedMatchEvent[];
  matchLabel: string;
  gameStartTime?: string;
  kills?: number;
  deaths?: number;
}>();

const emit = defineEmits<{
  close: [];
  play: [video: VideoItem, seekMs: number];
}>();

const sortOrder = ref<'asc' | 'desc'>('asc');
const orderedEvents = computed(() => {
  const start = parseAclLocalTime(props.gameStartTime ?? '');
  const rows = props.events.map((event, index) => {
    const ext = eventExtObject(event.rawEvent);
    const time = parseAclLocalTime(ext ? stringField(ext, 'EventTime') : '');
    return {
      event,
      index,
      time,
      elapsed: time !== undefined && start !== undefined ? Math.max(0, time - start) : undefined,
      key: JSON.stringify([event.video.video_id, event.rawEvent.event_id, time, event.type, index]),
    };
  });
  const direction = sortOrder.value === 'asc' ? 1 : -1;
  return rows.sort((a, b) => {
    if (a.time === undefined || b.time === undefined) {
      return Number(a.time === undefined) - Number(b.time === undefined) || a.index - b.index;
    }
    return direction * (a.time - b.time) || a.index - b.index;
  });
});

const visible = ref(true);
const eventDialogRef = ref<HTMLElement | null>(null);
const { onDialogTab } = useDialogFocus(eventDialogRef, () => visible.value, 'event');

function close() {
  visible.value = false;
  emit('close');
}

function onPlayEvent(video: VideoItem, seekMs: number) {
  emit('play', video, seekMs);
}

// Escape key
function onKeydown(e: KeyboardEvent) {
  if (e.key === 'Escape' && ownsTopModalLayer('event')) {
    e.preventDefault();
    e.stopPropagation();
    close();
  }
}

onMounted(() => {
  document.addEventListener('keydown', onKeydown, true);
});

onUnmounted(() => {
  document.removeEventListener('keydown', onKeydown, true);
});
</script>

<style scoped>
.event-list-modal-backdrop {
  position: fixed; inset: 0;
  z-index: 1100;
  display: flex; align-items: center; justify-content: center;
  background: oklch(0 0 0 / 0.7);
}
.event-list-modal {
  position: relative;
  width: min(640px, 92vw);
  max-height: 80vh;
  background: var(--surface-2);
  border: 1px solid var(--border);
  border-radius: var(--radius-lg);
  display: flex; flex-direction: column;
  overflow: hidden;
  outline: none;
}
.event-list-modal-close {
  position: absolute; top: 10px; right: 10px;
  width: 28px; height: 28px;
  z-index: 2;
}
.event-list-modal-header {
  padding: 14px 20px 12px;
  border-bottom: 1px solid var(--border-soft);
  background: var(--surface-2);
}
.event-list-modal-title {
  margin: 0;
  font-size: 14px;
  font-weight: var(--w-semibold);
  color: var(--ink);
  margin-bottom: 4px;
}
.event-list-modal-sub {
  display: flex; align-items: center;
  font-size: 12px;
  color: var(--ink-3);
  gap: 6px;
  flex-wrap: wrap;
}
.event-list-meta-kill  { color: var(--win);  font-family: var(--font-mono); }
.event-list-meta-death { color: var(--loss); font-family: var(--font-mono); }
.event-list-meta-sep   { color: var(--ink-4); }
.event-sort {
  margin-top: 8px;
  max-width: 100%;
  min-height: 28px;
  padding: 2px 8px;
  font: inherit;
  font-size: var(--step-3);
  color: var(--ink);
  background: var(--surface-3);
  border: 1px solid var(--border);
  border-radius: var(--radius-xs);
  color-scheme: dark;
}
.event-sort:focus-visible { outline: 1px solid var(--accent); outline-offset: 2px; }

.event-list-scroll {
  flex: 1;
  overflow-y: auto;
  padding: 4px 0 8px;
}

.event-list-row-head {
  display: grid;
  grid-template-columns: 56px 76px 1fr 130px 80px;
  align-items: center;
  gap: 12px;
  font-size: 11px;
  color: var(--ink-3);
  background: var(--surface);
  cursor: default;
  border-bottom: 1px solid var(--border);
  padding: 6px 16px;
  font-weight: var(--w-medium);
  letter-spacing: 0.04em;
}
.event-list-row-head:hover { background: var(--surface); }
.event-list-row-head::before { display: none; }

.event-list-modal-footer {
  display: flex; align-items: center; gap: 6px;
  padding: 10px 20px;
  font-size: 11px;
  color: var(--ink-3);
  background: var(--surface);
  border-top: 1px solid var(--border-soft);
}
</style>
