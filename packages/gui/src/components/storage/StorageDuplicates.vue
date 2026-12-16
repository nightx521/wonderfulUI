<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import type { MatchRecord } from '@wonderful-ui/parser';
import { convertFileSrc } from '../../tauri-adapter.ts';
import { fmtBytes } from '../../utils/library-stats.ts';
import { agentCn, mapCn } from '../../utils/filters.ts';
import {
  durationText, refKey,
  type DupProgress, type DuplicateGroup, type DuplicateScanReport, type StorageItem, type VideoRef,
} from '../../utils/storage.ts';
import WIcon from '../common/WIcon.vue';
import StarButton from './StarButton.vue';

const props = defineProps<{
  report: DuplicateScanReport | null;
  scanning: boolean;
  progress: DupProgress | null;
  selected: Set<string>;
  saving: boolean;
  loading: boolean;
  matches: Map<string, MatchRecord>;
  accountName: (r: VideoRef) => string;
  date: (ms: number) => string;
}>();

const emit = defineEmits<{
  scan: [];
  cancel: [];
  select: [item: StorageItem];
  selectGroup: [group: DuplicateGroup];
  applySuggested: [];
  clearSelection: [];
  star: [item: StorageItem];
  edit: [item: StorageItem];
  preview: [item: StorageItem];
  menu: [e: MouseEvent, item: StorageItem];
}>();

const brokenPosters = ref(new Set<string>());
const collapsed = ref(new Set<string>());

watch(() => props.report, () => {
  const valid = new Set(props.report?.groups.map(g => g.hash) ?? []);
  collapsed.value = new Set([...collapsed.value].filter(h => valid.has(h)));
});

const progressText = computed(() => {
  const p = props.progress;
  if (!p) return '正在准备重复检测…';
  if (p.phase === 'size') return `已完成大小初筛，待比对 ${p.total} 个候选视频…`;
  if (p.phase === 'sample') return `正在抽样比对同大小文件 (${p.done} / ${p.total})…`;
  return `正在逐字节校验视频内容 (${p.done} / ${p.total})…`;
});

function toggleCollapse(hash: string) {
  const next = new Set(collapsed.value);
  if (next.has(hash)) next.delete(hash);
  else next.add(hash);
  collapsed.value = next;
}

function posterOf(item: StorageItem): string {
  for (const r of item.refs) {
    const m = props.matches.get(refKey(r));
    const v = m?.videos.find(x => x.video_id === r.videoId && x.video_src === r.path);
    if (v?.video_poster) return v.video_poster;
  }
  return '';
}

function durationOf(item: StorageItem): number {
  const r = item.refs[0];
  if (!r) return 0;
  if (r.durationMs) return r.durationMs;
  const m = props.matches.get(refKey(r));
  return m?.videos.find(x => x.video_id === r.videoId && x.video_src === r.path)?.video_duration || 0;
}

function heroMapOf(item: StorageItem): string {
  const r = item.refs[0];
  if (!r) return '';
  const m = props.matches.get(refKey(r));
  if (!m) return r.map || '未知地图';
  return `${agentCn(m)} · ${mapCn(m)}`;
}

function allSelectedInGroup(group: DuplicateGroup): boolean {
  const eligible = group.items.filter(item => !item.problem);
  return eligible.length > 0 && eligible.every(item => props.selected.has(item.id));
}

function groupSelectedCount(group: DuplicateGroup): number {
  return group.items.filter(item => !item.problem && props.selected.has(item.id)).length;
}

function markPosterBroken(src: string) {
  const next = new Set(brokenPosters.value);
  next.add(src);
  brokenPosters.value = next;
}
</script>

<template>
  <div class="dup-pane">
    <div v-if="scanning" class="dup-state">
      <WIcon icon="ph:copy" :size="28" class="dup-icon" />
      <strong>正在检测内容完全相同的重复视频</strong>
      <p role="status">{{ progressText }}</p>
      <progress
        v-if="progress && progress.total > 0"
        :value="progress.done"
        :max="progress.total"
      />
      <progress v-else />
      <p class="sub">仅只读校验已登记的本机视频，不会改动任何源文件。</p>
      <button type="button" @click="emit('cancel')">停止检测</button>
    </div>

    <div v-else-if="!report" class="dup-state">
      <WIcon icon="ph:copy" :size="28" class="dup-icon" />
      <strong>精准查找完全相同的重复视频</strong>
      <p>
        仅检查资料库中已登记的本机视频：先按文件大小快速筛选，再逐字节比对内容完全一致的重复副本，避免误判不同片段。
      </p>
      <p class="sub">每组默认优先保留收藏、有备注或本机记录；清理副本时会先进入确认清单并移入独立回收站。</p>
      <button type="button" class="primary" :disabled="loading || saving" @click="emit('scan')">
        <WIcon icon="ph:magnifying-glass" :size="15" /> 开始检测重复视频
      </button>
    </div>

    <template v-else>
      <div class="dup-toolbar">
        <button type="button" :disabled="loading || saving" @click="emit('scan')">
          <WIcon icon="ph:arrows-clockwise" :size="14" /> 重新检测
        </button>
        <template v-if="report.groups.length">
          <button type="button" :disabled="loading || saving" @click="emit('applySuggested')">按建议勾选副本</button>
          <button type="button" :disabled="!selected.size" @click="emit('clearSelection')">取消选择</button>
        </template>
        <span class="sub push" role="status">
          <template v-if="report.cancelled">已停止 · </template>
          <template v-if="report.groups.length">
            发现 {{ report.groups.length }} 组重复（{{ report.duplicateFiles }} 个副本 · 预计可省 {{ fmtBytes(report.reclaimableBytes) }}）
          </template>
          <template v-else>
            已检查 {{ report.scannedFiles }} 个视频，未发现完全相同的重复副本
          </template>
          <template v-if="report.skippedFiles"> · 跳过 {{ report.skippedFiles }} 个不可用文件</template>
        </span>
      </div>

      <div v-if="!report.groups.length" class="dup-empty">
        <WIcon icon="ph:check" :size="26" class="ok-icon" />
        <strong>{{ report.cancelled ? '检测已停止，暂未发现重复视频' : '资料库很干净，没有重复视频' }}</strong>
        <p class="sub">
          已检查 {{ report.scannedFiles }} 个可用本机视频（其中 {{ report.hashedFiles }} 个大小相同的候选经过内容比对）。
        </p>
      </div>

      <div v-else class="dup-groups">
        <section
          v-for="(group, gIdx) in report.groups"
          :key="group.hash"
          class="dup-group"
          :class="{ collapsed: collapsed.has(group.hash) }"
        >
          <header class="dup-group-head">
            <button
              type="button"
              class="fold-btn"
              :aria-expanded="!collapsed.has(group.hash)"
              :aria-label="collapsed.has(group.hash) ? '展开第 ' + (gIdx + 1) + ' 组' : '折叠第 ' + (gIdx + 1) + ' 组'"
              @click="toggleCollapse(group.hash)"
            >
              <WIcon :icon="collapsed.has(group.hash) ? 'ph:caret-right' : 'ph:caret-down'" :size="13" />
            </button>
            <strong>第 {{ gIdx + 1 }} 组 · {{ group.items.length }} 份完全相同</strong>
            <span class="mono">单份 {{ fmtBytes(group.bytes) }}</span>
            <span class="sub">清理副本可省 {{ fmtBytes(group.reclaimableBytes) }}</span>
            <span v-if="groupSelectedCount(group)" class="picked-count">已选 {{ groupSelectedCount(group) }}</span>
            <span v-if="allSelectedInGroup(group)" class="warn" role="alert">
              <WIcon icon="ph:warning" :size="13" /> 该组未保留副本
            </span>
            <button
              type="button"
              class="group-pick push"
              :disabled="loading || saving"
              title="仅勾选本组建议清理的非收藏副本"
              @click="emit('selectGroup', group)"
            >
              仅选本组副本
            </button>
          </header>

          <div v-if="!collapsed.has(group.hash)" class="dup-list">
            <div
              v-for="(item, idx) in group.items"
              :key="item.id"
              class="dup-row"
              :class="{ checked: selected.has(item.id), keep: idx === 0 }"
              @contextmenu.prevent="emit('menu', $event, item)"
              @dblclick="!item.problem && emit('preview', item)"
            >
              <input
                type="checkbox"
                :checked="selected.has(item.id)"
                :disabled="!!item.problem"
                :aria-label="'选择重复视频 ' + item.name"
                :title="item.favorite ? '收藏视频需手动确认' : undefined"
                @change="emit('select', item)"
                @dblclick.stop
              >
              <div class="cover">
                <img
                  v-if="posterOf(item) && !brokenPosters.has(posterOf(item))"
                  :src="convertFileSrc(posterOf(item))"
                  loading="lazy"
                  alt=""
                  @error="markPosterBroken(posterOf(item))"
                >
                <WIcon v-else icon="ph:film-strip" :size="18" />
                <span>{{ durationText(durationOf(item)) }}</span>
              </div>
              <div class="summary">
                <div class="title">
                  <strong>{{ item.refs[0]?.kind || '未分类' }}</strong>
                  <span v-if="idx === 0" class="keep-badge">建议保留</span>
                  <span v-if="item.refs.length > 1" class="gold">共用 × {{ item.refs.length }}</span>
                </div>
                <span class="sub">{{ heroMapOf(item) }}</span>
                <span class="path mono" :title="item.refs[0]?.path || item.name">{{ item.refs[0]?.path || item.name }}</span>
                <button
                  v-if="item.note"
                  type="button"
                  class="note"
                  :title="item.note"
                  @dblclick.stop
                  @click="emit('edit', item)"
                >
                  <WIcon icon="ph:file-text" :size="12" /><span>{{ item.note }}</span>
                </button>
              </div>
              <div class="context">
                <span>{{ item.refs[0] ? accountName(item.refs[0]) : '未知账户' }}</span>
                <time>{{ item.refs[0] ? date(item.refs[0].time) : '日期未知' }}</time>
              </div>
              <div class="actions" @dblclick.stop>
                <button
                  type="button"
                  :title="item.note ? '编辑备注' : '添加备注'"
                  :aria-label="item.note ? '编辑备注' : '添加备注'"
                  @click="emit('edit', item)"
                >
                  <WIcon icon="ph:pencil-simple" :size="16" />
                </button>
                <button
                  type="button"
                  aria-label="预览"
                  title="预览 · 也可双击视频行"
                  :disabled="!!item.problem"
                  @click="emit('preview', item)"
                >
                  <WIcon icon="ph:play" :size="18" />
                </button>
                <StarButton :active="item.favorite" :disabled="saving || !!item.problem" @click="emit('star', item)" />
              </div>
            </div>
          </div>
        </section>
      </div>
    </template>
  </div>
</template>

<style scoped>
.dup-pane { flex: 1; min-height: 0; display: flex; flex-direction: column; background: var(--bg); overflow: hidden; }
.dup-state, .dup-empty {
  flex: 1; display: flex; flex-direction: column; align-items: center; justify-content: center;
  gap: 12px; padding: 36px 28px; text-align: center; max-width: 540px; margin: 0 auto;
}
.dup-state p, .dup-empty p { margin: 0; line-height: 1.65; color: var(--ink-2); }
.dup-state strong, .dup-empty strong { font-size: 16px; color: var(--ink); }
.dup-state progress { width: min(360px, 80vw); height: 6px; accent-color: var(--accent); }
.dup-icon { color: var(--accent); }
.ok-icon { color: var(--win); }
.dup-toolbar {
  display: flex; align-items: center; gap: 8px; flex-wrap: wrap;
  padding: 10px 20px; border-bottom: 1px solid var(--border); background: var(--surface);
  font-size: 12px; flex-shrink: 0;
}
/* 使用标准块级垂直滚动流，绝不使用 Grid + overflow:hidden，防止多组溢出时被浏览器压扁 */
.dup-groups {
  display: block; flex: 1; min-height: 0;
  overflow-y: auto; overflow-x: hidden;
  padding: 14px 20px;
}
.dup-group {
  display: block;
  border: 1px solid var(--border); border-radius: 8px; background: var(--surface);
}
.dup-group + .dup-group { margin-top: 14px; }
.dup-group-head {
  display: flex; align-items: center; gap: 10px; flex-wrap: wrap;
  padding: 9px 14px; background: var(--surface-2);
  border-bottom: 1px solid var(--border); border-radius: 7px 7px 0 0;
  font-size: 12px;
}
.dup-group.collapsed .dup-group-head { border-bottom: none; border-radius: 7px; }
.dup-group-head strong { font-size: 13px; color: var(--ink); }
.fold-btn { width: 26px; height: 26px; padding: 0; background: transparent; color: var(--ink-2); }
.fold-btn:hover:enabled { background: var(--surface-3); border-color: transparent; }
.group-pick { padding: 4px 8px; font-size: 12px; }
.picked-count {
  padding: 1px 6px; border-radius: 999px; font-size: 11px;
  background: var(--accent-soft); color: var(--ink); font-family: var(--font-mono);
}
.dup-list { display: block; }
.dup-row {
  display: flex; align-items: center; gap: 14px; padding: 10px 16px; min-height: 68px;
  border-bottom: 1px solid var(--border-soft); font-size: 12px; color: var(--ink-2);
}
.dup-row:last-child { border-bottom: none; border-radius: 0 0 7px 7px; }
.dup-row:hover { background: var(--surface-2); }
.dup-row.checked { background: color-mix(in oklch, var(--accent-soft) 52%, var(--surface)); }
input[type=checkbox] { width: 16px; height: 16px; margin: 0; accent-color: var(--accent); cursor: pointer; flex-shrink: 0; }
input:disabled { opacity: .4; cursor: not-allowed; }
.cover {
  position: relative; width: 84px; height: 48px; display: grid; place-items: center; flex-shrink: 0;
  background: var(--surface-3); border-radius: 5px; overflow: hidden; color: var(--ink-3);
}
.cover img { width: 100%; height: 100%; position: absolute; object-fit: cover; }
.cover span { position: absolute; bottom: 3px; right: 3px; background: #000c; color: white; padding: 1px 4px; border-radius: 3px; font: 11px var(--font-mono); }
.summary { flex: 1; min-width: 0; display: grid; gap: 3px; }
.title { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
.title strong { font-size: 13px; font-weight: var(--w-semibold); color: var(--ink); }
.keep-badge {
  display: inline-flex; align-items: center; padding: 1px 7px; border-radius: 999px;
  font-size: 11px; font-weight: var(--w-medium); color: var(--win); background: var(--win-dim, oklch(0.28 0.06 145));
}
.gold { color: var(--warn); white-space: nowrap; }
.path { font-size: 11px; color: var(--ink-3); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.mono, time { font-family: var(--font-mono); }
.context { display: grid; gap: 3px; width: 150px; flex-shrink: 0; font-size: 12px; }
.context span, .context time { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.note {
  display: inline-flex; align-items: center; gap: 5px; justify-self: start; max-width: 100%;
  padding: 2px 4px; color: var(--warn); background: transparent; border: none; cursor: pointer; font-size: 12px;
}
.note span { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.actions { display: flex; align-items: center; gap: 6px; flex-shrink: 0; }
button {
  display: inline-flex; align-items: center; justify-content: center; gap: 6px;
  font: inherit; white-space: nowrap; color: var(--ink-2); cursor: pointer;
  padding: 6px 10px; border-radius: var(--radius); background: var(--surface-3); border: 1px solid transparent;
}
.actions button { width: 34px; height: 34px; padding: 0; background: transparent; }
button:hover:enabled { color: var(--ink); border-color: var(--ink-4); }
.actions button:hover:enabled { background: var(--surface-3); border-color: transparent; }
button:disabled { opacity: .45; cursor: default; }
button:focus-visible, input:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; }
.primary { background: var(--accent); color: var(--accent-ink); font-weight: var(--w-semibold); padding: 8px 16px; }
.primary:hover:enabled { background: var(--accent-hi); }
.push { margin-left: auto; }
.sub { color: var(--ink-2); }
.warn { display: inline-flex; align-items: center; gap: 4px; color: var(--warn); font-weight: var(--w-medium); }
</style>
