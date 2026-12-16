<template>
  <div
    :id="optionId"
    class="match-row"
    :class="{ 'is-selected': isSelected, 'is-focused': isFocused }"
    :data-match-id="match.matches_id"
    :data-tip="tooltipText"
    role="option"
    tabindex="-1"
    :aria-selected="isSelected"
    :aria-label="rowAriaLabel"
    @click="$emit('click')"
    @dblclick="$emit('dblclick')"
    @contextmenu.prevent="$emit('contextmenu', $event)"
  >
    <div class="match-cover" aria-hidden="true">
      <img
        v-if="mapSrc"
        class="cover-bg"
        :src="mapSrc"
        alt=""
        loading="lazy"
        decoding="async"
        fetchpriority="low"
        @error="onMapBgError"
      />
      <div v-else class="cover-bg-fallback">{{ agentInitial }}</div>
      <img
        v-if="heroSrc"
        class="hero-img"
        :src="heroSrc"
        :alt="agentName"
        loading="lazy"
        decoding="async"
        @error="onHeroError"
      />
      <div v-else class="hero-placeholder" :style="{ '--hue': heroHue }">
        {{ agentInitial }}
      </div>
      <div v-if="badge" :class="'cover-badge cover-badge-' + badge.type" :aria-label="badge.ariaLabel" :title="badge.title">
        <WIcon :icon="badge.icon" :size="9" />
        {{ badge.type.toUpperCase() }}
      </div>
    </div>
    <div class="match-meta">
      <div class="match-line match-line-1">
        <span class="match-heading">
          <span class="match-agent">{{ agentName }}</span>
          <WIcon v-if="matchMark?.favorite" icon="ph:star-fill" :size="12" class="match-star-badge" title="已收藏对局" aria-label="已收藏对局" />
          <RankBadge v-if="rank" :rank="rank" />
        </span>
        <span
          class="match-result-pill"
          :class="resultClass"
          :aria-label="resultAriaLabel"
          :data-tip="resultAriaLabel"
        >{{ resultText }} {{ matchScore }}</span>
      </div>
      <div class="match-line match-line-2">
        <span class="match-map">{{ mapName }}</span>
        <span v-if="modeText" class="match-mode">
          <img
            v-if="modeIconSrc"
            class="mode-icon mode-icon-sm"
            :src="modeIconSrc"
            alt=""
            loading="lazy"
            decoding="async"
            @error="onModeIconError"
          />
          {{ modeText }}
        </span>
      </div>
      <div class="match-line match-line-3">
        <span class="match-performance">
          <span class="match-kda" :data-tip="statsHint || undefined">{{ kdaText }}</span>
          <span v-for="moment in moments" :key="moment.tone" class="match-moment"
            :class="`moment-${moment.tone}`" :title="moment.description" :data-tip="moment.description"
            :aria-label="moment.description">{{ moment.label }}</span>
        </span>
        <span class="match-video-chip">
          <WIcon icon="ph:video" :size="10" />
          × {{ match.videos.length }}
          <template v-if="stars"><WIcon icon="ph:star-fill" :size="11" class="star-count" /> {{ stars }}</template>
        </span>
      </div>
      <div class="match-footer">
        <span class="match-time">{{ timeText }}</span>
        <span class="match-sep-dot">·</span>
        <span class="match-account">{{ accountLabel }}</span>
        <span v-if="matchMark?.note" class="match-note-pill" :title="'对局备注：' + matchMark.note">
          <WIcon icon="ph:file-text" :size="11" />
        </span>
        <span v-if="reason" class="search-hit" :title="reason">命中 {{ reason }}</span>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import WIcon from '../common/WIcon.vue';
import RankBadge from './RankBadge.vue';
import { matchRank, matchMomentBadges } from '../../utils/match-badges.ts';
import { convertFileSrc } from '../../tauri-adapter.ts';
import { useStorageStore } from '../../stores/storage.ts';
import { useAccountStore } from '../../stores/account.ts';
import { agentCn, mapCn, modeCn, fmtScore } from '../../utils/filters.ts';
import { matchOptionId } from '../../utils/match-listbox.ts';
import { resolveMatchAssetSrc } from '../../utils/valorant-assets.ts';
import type { MatchRecord } from '@wonderful-ui/parser';
import { resolveMatchResult } from '../../utils/match-result.ts';
import { matchAchievement } from '../../utils/match-metadata.ts';
import { statText, statsNote } from '../../utils/match-stats.ts';

const props = defineProps<{
  match: MatchRecord;
  isSelected: boolean;
  /** Keyboard active option — only true while the listbox owns focus. */
  isFocused?: boolean;
  accountLabel: string;
  reason?: string;
}>();

defineEmits<{
  click: [];
  dblclick: [];
  contextmenu: [e: MouseEvent];
}>();

const account = useAccountStore();
const storage = useStorageStore();
const matchMark = computed(() => storage.matchMarkOf(props.match));
const stars = computed(() => props.match.videos.filter(v => storage.marks.get(v.video_src)?.favorite).length);

// Real DOM id required by listbox aria-activedescendant.
const optionId = computed(() => matchOptionId(props.match.matches_id));

const mapBgFailed = ref(false);
const heroFailed = ref(false);
const modeIconFailed = ref(false);

watch(() => props.match, () => {
  // A library refresh keeps the stable match id/key but replaces its object.
  // Do not retain failures from obsolete asset URLs across that replacement.
  mapBgFailed.value = false;
  heroFailed.value = false;
  modeIconFailed.value = false;
});

const agentName = computed(() => agentCn(props.match));
const agentInitial = computed(() => agentName.value[0]?.toUpperCase() ?? '?');
const mapName = computed(() => mapCn(props.match));
const modeText = computed(() => modeCn(props.match));
const matchScore = computed(() => fmtScore(props.match));
const result = computed(() => resolveMatchResult(props.match));
const resultText = computed(() => result.value.label);
const resultClass = computed(() => result.value.className);
const resultAriaLabel = computed(() => result.value.ariaLabel);
const kdaText = computed(() =>
  ['kills', 'deaths', 'assists'].map(key => statText(props.match, key as 'kills')).join('/')
);
const statsHint = computed(() => statsNote(props.match));
const rank = computed(() => matchRank(props.match));
const moments = computed(() => matchMomentBadges(props.match));

const timeText = computed(() => {
  const d = new Date(props.match.matches_time);
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}  ${pad(d.getHours())}:${pad(d.getMinutes())}`;
});

const heroHue = computed(() => {
  let hue = 0;
  for (const c of agentName.value) hue = (hue * 31 + c.charCodeAt(0)) % 360;
  return String(hue);
});

const mapSrc = computed(() =>
  resolveMatchAssetSrc(props.match, 'map_image', account.assetPathCache, convertFileSrc, mapBgFailed.value),
);
const heroSrc = computed(() =>
  resolveMatchAssetSrc(props.match, 'hero_image', account.assetPathCache, convertFileSrc, heroFailed.value),
);
const modeIconSrc = computed(() =>
  resolveMatchAssetSrc(props.match, 'game_mode_icon', account.assetPathCache, convertFileSrc, modeIconFailed.value),
);

const badge = computed(() => {
  const type = matchAchievement(props.match);
  if (type !== 'mvp' && type !== 'svp') return null;
  const isMvp = type === 'mvp';
  return {
    type,
    ariaLabel: isMvp ? '本局获得 MVP' : '本局获得 SVP',
    title: isMvp ? '本局获得 MVP' : '本局获得 SVP',
    icon: isMvp ? 'ph:crown' : 'ph:medal',
  };
});

const tooltipText = computed(() =>
  `${agentName.value}  ·  ${resultAriaLabel.value}  ·  ${mapName.value}\n${props.accountLabel}\n${timeText.value}\n${props.match.matches_id}${rank.value ? `\n${rank.value.description}` : ''}${moments.value.length ? `\n${moments.value.map(moment => moment.description).join('、')}` : ''}`
);

const rowAriaLabel = computed(() => {
  return `${agentName.value} · ${mapName.value} · ${resultAriaLabel.value} · ${props.accountLabel} · ${timeText.value}${rank.value ? ` · ${rank.value.description}` : ''}${moments.value.length ? ` · ${moments.value.map(moment => moment.description).join('、')}` : ''}`;
});

function onMapBgError() { mapBgFailed.value = true; }
function onHeroError() { heroFailed.value = true; }
function onModeIconError() { modeIconFailed.value = true; }
</script>

<style scoped>
.match-row {
  display: grid;
  grid-template-columns: 88px 1fr;
  gap: 12px;
  align-items: center;
  min-height: var(--row-h);
  padding: 8px;
  background: var(--surface);
  border: 1px solid var(--border-soft);
  border-radius: var(--radius);
  cursor: pointer;
  transition:
    background 120ms ease-out,
    border-color 120ms ease-out,
    transform 160ms cubic-bezier(0.16, 1, 0.3, 1);
}
.match-row:hover {
  background: var(--surface-2);
  border-color: var(--ink-4);
}
.match-row.is-selected {
  background: var(--surface-2);
  border-color: var(--accent);
}
/*
 * Keyboard-active option only (aria-activedescendant + keyboard modality).
 * Mouse selection uses .is-selected alone — never stack a second ring on click.
 * Use a cool inset ring (not accent red) so it never reads as "double select".
 */
.match-row.is-focused:not(.is-selected) {
  box-shadow: inset 0 0 0 2px var(--ink-2);
}
/* Active + selected: slightly brighter inset, still not a second accent outline */
.match-row.is-selected.is-focused {
  box-shadow: inset 0 0 0 1px color-mix(in oklch, var(--ink) 70%, transparent);
}
.match-cover {
  width: 88px; height: 72px;
  background: var(--bg);
  border-radius: 4px;
  position: relative;
  overflow: hidden;
  /* flat by design: depth comes from tonal layers, not shadows
     (DESIGN.md "Flat-By-Default Rule"). */
}
.cover-placeholder {
  font-size: 28px; font-weight: var(--w-bold); color: var(--ink-3);
}
.cover-placeholder-lg { font-size: 80px; }
.cover-img {
  width: 100%; height: 100%; object-fit: cover;
  display: block;
  border-radius: 4px;
}
.cover-bg {
  position: absolute; inset: 0;
  width: 100%; height: 100%;
  object-fit: cover;
  transform: scale(1.05);
  z-index: 0;
}
.cover-bg-fallback {
  position: absolute; inset: 0;
  background: var(--bg);
  display: flex; align-items: center; justify-content: center;
  font-size: 22px; font-weight: var(--w-bold); color: var(--ink-3);
  z-index: 0;
}

.match-cover::after {
  content: '';
  position: absolute;
  inset: 0;
  background: radial-gradient(ellipse at bottom right, rgba(0, 0, 0, 0.48) 0%, rgba(0, 0, 0, 0.23) 30%, rgba(0, 0, 0, 0.08) 60%, rgba(0, 0, 0, 0.04) 100%);
  pointer-events: none;
  z-index: 1;
}

.match-cover .hero-img,
.match-cover .hero-placeholder {
  position: absolute;
  width: 36px; height: 36px;
  border-radius: 50%;
  bottom: 3px; right: 3px;
  z-index: 2;
  font-size: 15px;
  border: 1px solid oklch(1 0 0 / 0.1);
  object-fit: cover;
}

.cover-badge {
  position: absolute;
  top: 4px; left: 4px;
  z-index: 3;
  display: inline-flex;
  align-items: center;
  gap: 3px;
  padding: 2px 6px;
  border-radius: 8px;
  font-size: 9px;
  font-weight: var(--w-semibold);
  font-family: var(--font-sans);
  line-height: 1;
  letter-spacing: 0.3px;
  pointer-events: none;
  border: 1px solid oklch(0 0 0 / 0.25);
}
.cover-badge-mvp {
  background: oklch(0.86 0.14 90);
  color: oklch(0.22 0.06 60);
  text-shadow: 0 1px 0 oklch(1 0 0 / 0.2);
}
.cover-badge-svp {
  background: oklch(0.65 0.24 305);
  color: oklch(0.99 0.01 300);
  text-shadow: 0 1px 0 oklch(0.10 0 0 / 0.35);
}

.match-meta { min-width: 0; display: flex; flex-direction: column; gap: 2px; }
.match-line {
  display: flex; align-items: center; justify-content: space-between;
  gap: 8px;
}
.match-line-1 { font-size: 13px; }
.match-heading { display: flex; align-items: center; gap: 8px; min-width: 0; }
.match-heading .match-agent { flex-shrink: 0; }
.match-result-pill { flex-shrink: 0; }
.match-performance { display: flex; align-items: center; gap: 6px; min-width: 0; }
.match-moment { flex-shrink: 0; padding: 1px 5px; border-radius: 4px;
  font-size: 10px; font-weight: var(--w-semibold); line-height: 16px; white-space: nowrap; }
.moment-four { background: oklch(0.31 0.09 285); color: oklch(0.88 0.08 285); }
.moment-five { background: oklch(0.82 0.13 85); color: oklch(0.22 0.045 60); }
.match-line-2 { font-size: 12px; color: var(--ink-3); }
.match-line-3 { font-size: 12px; color: var(--ink-2); }
.match-footer {
  display: flex; align-items: center; gap: 5px;
  margin-top: 2px;
  font-size: 11px;
  color: var(--ink-3);
  min-width: 0;
}
.match-sep-dot { color: var(--ink-4); font-family: var(--font-mono); font-size: 11px; }
.match-account {
  color: var(--ink-3);
  font-family: var(--font-sans);
  font-size: 11px;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.match-time    { font-family: var(--font-mono); color: var(--ink-3); font-size: 12px; flex-shrink: 0; }
.match-result  {
  font-weight: var(--w-bold); font-family: var(--font-mono); font-size: 12px;
  width: 18px; text-align: center;
  padding: 1px 4px; border-radius: 3px;
}
.match-result.result-win  { color: var(--win); background: var(--win-soft); }
.match-result.result-loss { color: var(--loss); background: var(--loss-soft); }
.match-agent { color: var(--ink); font-weight: var(--w-medium); }
.match-map   { color: var(--ink-2); font-family: var(--font-sans); font-size: 12px; }
.match-sep   { color: var(--ink-4); font-family: var(--font-mono); font-size: 12px; }
.match-kda   { color: var(--ink-2); font-family: var(--font-mono); font-size: 12px; font-weight: var(--w-medium); }
.match-mode  {
  display: inline-flex; align-items: center; gap: 4px;
  font-size: 10px;
  color: var(--ink-3);
  background: var(--surface-2);
  border: 1px solid var(--border-soft);
  border-radius: 999px;
  padding: 1px 7px;
  font-family: var(--font-sans);
  letter-spacing: 0.02em;
}
.match-video-chip {
  display: inline-flex; align-items: center; gap: 3px;
  font-size: 10px;
  color: var(--ink-3);
  background: var(--surface-2);
  border: 1px solid var(--border-soft);
  border-radius: 999px;
  padding: 1px 7px;
  font-family: var(--font-sans);
  letter-spacing: 0.02em;
  flex-shrink: 0;
}
.search-hit { margin-left: 8px; color: var(--warn); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; min-width: 0; }
.star-count, .match-star-badge { color: var(--warn); flex-shrink: 0; }
.match-note-pill { display: inline-flex; align-items: center; margin-left: 6px; color: var(--warn); flex-shrink: 0; }
</style>
