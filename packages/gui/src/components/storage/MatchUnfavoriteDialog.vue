<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue';
import { useStorageStore } from '../../stores/storage.ts';
import { useDialogFocus } from '../../utils/dialog-focus.ts';
import { ownsTopModalLayer } from '../../utils/modal-layer.ts';
import { agentCn, mapCn } from '../../utils/filters.ts';

const storage = useStorageStore();
const dialog = ref<HTMLElement | null>(null);
const prompt = computed(() => storage.unfavoriteMatchPrompt);
const { onDialogTab } = useDialogFocus(dialog, () => !!prompt.value, 'note');

function close() {
  if (!storage.changing && ownsTopModalLayer('note')) {
    storage.unfavoriteMatchPrompt = null;
  }
}

function choose(cascadeVideos: boolean) {
  const current = prompt.value;
  if (!current || storage.changing) return;
  void storage.toggleMatchFavorite(current.match, cascadeVideos);
}

function onKeydown(event: KeyboardEvent) {
  if (!ownsTopModalLayer('note') || event.isComposing || event.key !== 'Escape') return;
  event.preventDefault();
  event.stopPropagation();
  close();
}

onMounted(() => {
  window.addEventListener('keydown', onKeydown, true);
});
onUnmounted(() => {
  window.removeEventListener('keydown', onKeydown, true);
});
</script>

<template>
  <Teleport to="body">
    <div v-if="prompt" class="video-note-backdrop" @mousedown.self="close">
      <section
        ref="dialog"
        class="unfav-card"
        role="dialog"
        aria-modal="true"
        aria-labelledby="unfav-match-title"
        tabindex="-1"
        @keydown.tab="onDialogTab"
      >
        <h2 id="unfav-match-title">取消收藏对局</h2>
        <p class="sub">{{ agentCn(prompt.match) }} · {{ mapCn(prompt.match) }}</p>
        <p class="desc">
          本局当前有 <strong>{{ prompt.starredCount }}</strong> 个已收藏视频。请选择是否一并取消这些视频的收藏保护：
        </p>
        <footer>
          <button type="button" class="video-note-close" :disabled="storage.changing" @click="close">取消</button>
          <button type="button" :disabled="storage.changing" @click="choose(false)">仅取消对局收藏</button>
          <button type="button" class="primary" :disabled="storage.changing" @click="choose(true)">一并取消局内视频收藏</button>
        </footer>
      </section>
    </div>
  </Teleport>
</template>

<style scoped>
.video-note-backdrop { position: fixed; inset: 0; z-index: 1360; display: grid; place-items: center; background: #0009; }
.unfav-card {
  width: min(460px, 92vw); background: var(--surface); border: 1px solid var(--border);
  border-radius: 10px; padding: 22px; box-shadow: 0 20px 70px #0008; outline: none;
}
h2 { font-size: 17px; margin: 0 0 6px; color: var(--ink); }
.sub { margin: 0 0 12px; font-size: 12px; color: var(--ink-3); }
.desc { margin: 0; font-size: 13px; line-height: 1.65; color: var(--ink-2); }
.desc strong { color: var(--warn); }
footer { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; margin-top: 20px; }
footer button:first-child { margin-right: auto; }
button {
  background: var(--surface-3); padding: 7px 12px; border-radius: var(--radius);
  color: var(--ink); cursor: pointer; font: 13px var(--font-sans); border: 1px solid transparent;
}
button:hover:enabled { border-color: var(--ink-4); }
.primary { background: var(--accent); color: var(--accent-ink); font-weight: var(--w-semibold); }
.primary:hover:enabled { background: var(--accent-hi); border-color: transparent; }
button:disabled { opacity: .45; cursor: default; }
button:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; }
</style>
