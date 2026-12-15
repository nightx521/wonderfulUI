<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import WIcon from '../common/WIcon.vue';
const props = defineProps<{ active: boolean; disabled?: boolean }>();
const effect = ref('');
const label = computed(() => props.active ? '取消收藏' : '收藏');
watch(() => props.active, active => { effect.value = active ? 'added' : 'removed'; });
</script>

<template>
  <button type="button" class="star-button" :class="effect" :title="label" :aria-label="label" :aria-pressed="active"
    :disabled="disabled" @dblclick.stop @animationend.self="effect = ''">
    <WIcon :icon="active ? 'ph:star-fill' : 'ph:star'" :size="17" />
  </button>
</template>

<style scoped>
.star-button { position: relative; display: grid; place-items: center; width: 34px; height: 34px; background: transparent; color: var(--ink-2); border-radius: var(--radius); cursor: pointer; }
.star-button:hover { background: var(--surface-3); color: var(--ink); }
.star-button[aria-pressed=true] { color: var(--warn); }
.star-button:focus-visible { outline: 2px solid var(--focus); }
.star-button:disabled { cursor: progress; }
@media (prefers-reduced-motion: no-preference) {
  .added { animation: pop 320ms ease-out; }
  .removed { animation: shrink 240ms ease-out; }
  .added::after { content: ''; position: absolute; width: 3px; height: 3px; border-radius: 50%; opacity: 0; pointer-events: none;
    box-shadow: 0 -14px, 12px -7px, 12px 7px, 0 14px, -12px 7px, -12px -7px; animation: sparks 300ms ease-out; }
}
@keyframes pop { 35% { transform: scale(1.3); } 70% { transform: scale(.94); } }
@keyframes shrink { 40% { transform: scale(.74); } }
@keyframes sparks { from { transform: scale(.5); opacity: 1; } to { transform: scale(1.55); opacity: 0; } }
</style>
