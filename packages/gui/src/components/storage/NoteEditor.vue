<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref } from 'vue';
import { useStorageStore } from '../../stores/storage.ts';
import { invoke } from '../../tauri-adapter.ts';
import { useDialogFocus } from '../../utils/dialog-focus.ts';
import { ownsTopModalLayer } from '../../utils/modal-layer.ts';

const storage = useStorageStore();
const { item, onSaved } = storage.editing!;
const text = ref(item.note || '');
const count = computed(() => Array.from(text.value).length);
const saving = ref(false);
const error = ref('');
const dialog = ref<HTMLElement | null>(null);
const { onDialogTab } = useDialogFocus(dialog, () => !!storage.editing, 'note');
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
  if (!saving.value && ownsTopModalLayer('note')) storage.editing = null;
}
async function save() {
  if (saving.value || count.value > 500) return;
  saving.value = true;
  const note = text.value.trim();
  const path = item.deletedAt ? null : (item.refs[0]?.path || null);
  try {
    await invoke('storage_note', { id: item.id, note, ...(path ? { path } : {}) });
    if (!item.deletedAt) storage.updateMarks([{ ...item, note }]);
    onSaved?.(note);
    storage.editing = null;
  } catch { error.value = '未保存，请核对视频状态后重试。'; }
  finally { saving.value = false; }
}
</script>

<template>
  <Teleport to="body">
    <div class="video-note-backdrop" @mousedown.self="close">
      <form ref="dialog" role="dialog" aria-modal="true" aria-labelledby="note-title" tabindex="-1"
        @keydown.tab="onDialogTab" @submit.prevent="save">
        <h2 id="note-title">{{ item.note ? '编辑备注' : '添加备注' }} · {{ item.refs[0]?.kind }}</h2>
        <p :title="item.name">{{ item.name }}</p>
        <textarea v-model="text" aria-label="视频备注" :disabled="saving" placeholder="写下关键词或想记住的瞬间…" rows="5"
          @keydown.ctrl.enter.prevent="save" />
        <div class="hint"><span>仅保存在本机 · Ctrl + Enter 保存</span><span :class="{ danger: count > 500 }">{{ count }} / 500</span></div>
        <p v-if="error" class="danger" role="alert">{{ error }}</p>
        <footer>
          <button type="button" :disabled="saving || !text" @click="text = ''">清空</button>
          <button type="button" class="video-note-close" :disabled="saving" @click="close">取消</button>
          <button class="primary" :disabled="saving || count > 500">{{ !text.trim() && item.note ? '删除备注' : '保存' }}</button>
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
