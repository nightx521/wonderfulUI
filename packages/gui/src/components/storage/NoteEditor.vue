<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref } from 'vue';
import { useStorageStore } from '../../stores/storage.ts';
import { invoke } from '../../tauri-adapter.ts';
import { useDialogFocus } from '../../utils/dialog-focus.ts';
import { ownsTopModalLayer } from '../../utils/modal-layer.ts';
import { agentCn, mapCn } from '../../utils/filters.ts';

const storage = useStorageStore();
const videoTarget = storage.editing;
const matchTarget = storage.editingMatch;
const initialNote = videoTarget
  ? (videoTarget.item.note || '')
  : (matchTarget ? (storage.matchMarkOf(matchTarget)?.note || '') : '');
const text = ref(initialNote);
const count = computed(() => Array.from(text.value).length);
const saving = ref(false);
const error = ref('');
const dialog = ref<HTMLElement | null>(null);
const { onDialogTab } = useDialogFocus(dialog, () => !!(storage.editing || storage.editingMatch), 'note');

const title = computed(() => {
  if (videoTarget) {
    return `${videoTarget.item.note ? '编辑备注' : '添加备注'} · ${videoTarget.item.refs[0]?.kind ?? '视频'}`;
  }
  return initialNote ? '编辑对局备注' : '添加对局备注';
});
const subtitle = computed(() => {
  if (videoTarget) return videoTarget.item.name;
  if (matchTarget) return `${agentCn(matchTarget)} · ${mapCn(matchTarget)}`;
  return '';
});
const placeholder = computed(() => videoTarget ? '写下关键词或想记住的瞬间…' : '记录这局的队友、翻盘或想记住的细节…');

function onKeydown(event: KeyboardEvent) {
  if (!ownsTopModalLayer('note') || event.isComposing || event.key !== 'Escape') return;
  event.preventDefault();
  event.stopPropagation();
  close();
}
onMounted(() => {
  window.addEventListener('keydown', onKeydown, true);
  void nextTick(() => dialog.value?.querySelector('textarea')?.focus());
});
onUnmounted(() => {
  window.removeEventListener('keydown', onKeydown, true);
});

function close() {
  if (!saving.value && ownsTopModalLayer('note')) {
    storage.editing = null;
    storage.editingMatch = null;
  }
}
async function save() {
  if (saving.value || count.value > 500) return;
  saving.value = true;
  error.value = '';
  const note = text.value.trim();
  try {
    if (videoTarget) {
      const { item, onSaved } = videoTarget;
      const path = item.deletedAt ? null : (item.refs[0]?.path || null);
      await invoke('storage_note', { id: item.id, note, ...(path ? { path } : {}) });
      if (!item.deletedAt) storage.updateMarks([{ ...item, note }]);
      onSaved?.(note);
      storage.editing = null;
    } else if (matchTarget) {
      await storage.saveMatchNote(matchTarget, note);
      storage.editingMatch = null;
    }
  } catch {
    error.value = videoTarget ? '未保存，请核对视频状态后重试。' : '未保存，请刷新资料库后重试。';
  } finally {
    saving.value = false;
  }
}
</script>

<template>
  <Teleport to="body">
    <div class="video-note-backdrop" @mousedown.self="close">
      <form ref="dialog" role="dialog" aria-modal="true" aria-labelledby="note-title" tabindex="-1"
        @keydown.tab="onDialogTab" @submit.prevent="save">
        <h2 id="note-title">{{ title }}</h2>
        <p :title="subtitle">{{ subtitle }}</p>
        <textarea v-model="text" :aria-label="videoTarget ? '视频备注' : '对局备注'" :disabled="saving" :placeholder="placeholder" rows="5"
          @keydown.ctrl.enter.prevent="save" />
        <div class="hint"><span>仅保存在本机 · Ctrl + Enter 保存</span><span :class="{ danger: count > 500 }">{{ count }} / 500</span></div>
        <p v-if="error" class="danger" role="alert">{{ error }}</p>
        <footer>
          <button type="button" :disabled="saving || !text" @click="text = ''">清空</button>
          <button type="button" class="video-note-close" :disabled="saving" @click="close">取消</button>
          <button class="primary" :disabled="saving || count > 500">{{ !text.trim() && initialNote ? '删除备注' : '保存' }}</button>
        </footer>
      </form>
    </div>
  </Teleport>
</template>

<style scoped>
.video-note-backdrop { position: fixed; inset: 0; z-index: 1360; display: grid; place-items: center; background: #0009; }
form { width: min(440px, 92vw); background: var(--surface); border: 1px solid var(--border); border-radius: 10px; padding: 22px; box-shadow: 0 20px 70px #0008; }
h2 { font-size: 17px; margin: 0; }
p, .hint { color: var(--ink-2); font-size: 12px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
textarea { width: 100%; padding: 10px; resize: vertical; max-height: 48vh; background: var(--bg); border: 1px solid var(--border); border-radius: var(--radius); color: var(--ink); font: 14px/1.6 var(--font-sans); }
textarea:focus { outline: 1px solid var(--accent); }
footer, .hint { display: flex; align-items: center; gap: 8px; margin-top: 10px; }
footer { margin-top: 18px; }
footer button:first-child, .hint span:first-child { margin-right: auto; }
button { background: var(--surface-3); padding: 7px 13px; border-radius: var(--radius); color: var(--ink); cursor: pointer; }
.primary { background: var(--accent); color: var(--accent-ink); }
button:disabled { opacity: .45; }
.danger { color: var(--accent-hi); }
</style>
