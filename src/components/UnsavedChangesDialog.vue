<template>
  <dialog
    ref="dialog"
    class="modal-backdrop"
    aria-labelledby="unsaved-title"
    aria-describedby="unsaved-body"
    @click.self="cancel"
    @cancel.prevent="cancel"
    @keydown.stop="onKey"
  >
    <div class="modal">
      <h2 id="unsaved-title" class="modal-title">{{ options.title }}</h2>
      <p id="unsaved-body" class="modal-body">{{ options.body }}</p>
      <div class="modal-actions">
        <button ref="cancelBtn" class="btn" :class="defaultCancel ? 'btn-primary' : 'btn-ghost'" @click="cancel">{{ options.cancelLabel }}</button>
        <button ref="discardBtn" class="btn btn-ghost" @click="resolveUnsavedPrompt('discard')">{{ options.discardLabel }}</button>
        <button ref="saveBtn" class="btn" :class="defaultCancel ? 'btn-ghost' : 'btn-primary'" @click="resolveUnsavedPrompt('save')">{{ options.saveLabel }}</button>
      </div>
    </div>
  </dialog>
</template>

<script setup lang="ts">
import { computed, ref, watchPostEffect } from 'vue';
import { useUnsavedPromptState, resolveUnsavedPrompt } from '../composables/useUnsavedPrompt';
import { useMarkdownPreview } from '../composables/useMarkdownPreview';
import { useSettingsStore } from '../stores/settings';

const { isOpen, options } = useUnsavedPromptState();
const { getEditorView, getPreviewElement } = useMarkdownPreview();
const settings = useSettingsStore();
const dialog = ref<HTMLDialogElement | null>(null);
const cancelBtn = ref<HTMLButtonElement | null>(null);
const discardBtn = ref<HTMLButtonElement | null>(null);
const saveBtn = ref<HTMLButtonElement | null>(null);
const defaultCancel = computed(() => options.value.defaultChoice === 'cancel');
const cancel = () => resolveUnsavedPrompt('cancel');

watchPostEffect(() => {
  const element = dialog.value;
  if (!element) return;

  if (isOpen.value && !element.open) {
    element.showModal();
    (defaultCancel.value ? cancelBtn : saveBtn).value?.focus();
  } else if (!isOpen.value && element.open) {
    element.close();
    if (settings.layoutMode === 'preview') getPreviewElement()?.focus({ preventScroll: true });
    else getEditorView()?.focus();
  }
});

function onKey(event: KeyboardEvent) {
  if (event.isComposing) return;
  if (event.key === 'Escape') {
    event.preventDefault();
    cancel();
  } else if (event.key === 'Tab') {
    event.preventDefault();
    const buttons = [cancelBtn.value, discardBtn.value, saveBtn.value];
    const index = buttons.findIndex((button) => button === document.activeElement);
    const next = (index + (event.shiftKey ? -1 : 1) + buttons.length) % buttons.length;
    buttons[next]?.focus();
  }
  // Enter and Space use the focused button's native activation.
}
</script>

<style scoped>
.modal-backdrop {
  position: fixed;
  inset: 0;
  width: 100%;
  height: 100%;
  max-width: none;
  max-height: none;
  margin: 0;
  padding: 0;
  border: 0;
  background: transparent;
}

.modal-backdrop[open] {
  display: grid;
  place-items: center;
}

.modal-backdrop::backdrop {
  background: rgba(0, 0, 0, 0.45);
  backdrop-filter: blur(2px);
}

.modal {
  min-width: 340px;
  max-width: 440px;
  background: var(--bg-color);
  border: 1px solid var(--border-color);
  border-radius: 12px;
  padding: 1.25rem 1.5rem 1.1rem;
  box-shadow: 0 24px 60px rgba(0, 0, 0, 0.35);
  color: var(--text-color);
}

.modal-title {
  margin: 0 0 0.4rem;
  font-size: 1.05rem;
  font-weight: 600;
}

.modal-body {
  margin: 0 0 1.1rem;
  font-size: 0.875rem;
  color: var(--text-muted);
  line-height: 1.5;
}

.modal-actions {
  display: flex;
  justify-content: flex-end;
  gap: 0.5rem;
}

.btn {
  padding: 0.45rem 0.95rem;
  border-radius: 6px;
  border: 1px solid transparent;
  font-size: 0.8125rem;
  font-weight: 500;
  cursor: pointer;
  transition: background 0.15s, border-color 0.15s, transform 0.1s;
}

.btn:active { transform: scale(0.97); }

.btn-ghost {
  background: transparent;
  color: var(--text-color);
  border-color: var(--border-color);
}
.btn-ghost:hover { background: var(--btn-hover); }

.btn-primary {
  background: var(--accent-color);
  color: white;
}
.btn-primary:hover { filter: brightness(1.08); }

.btn:focus-visible {
  outline: 2px solid var(--accent-color);
  outline-offset: 2px;
}
</style>
