<script setup lang="ts">
import { ref, watch } from "vue";
import { confirmation } from "../composables/useConfirmation";
import { useI18n } from "../i18n";

const { t } = useI18n();
const dialog = ref<HTMLDialogElement | null>(null);
const cancelButton = ref<HTMLButtonElement | null>(null);

watch([dialog, confirmation], ([element, request]) => {
  if (!element) return;
  if (request) {
    if (!element.open) element.showModal();
    cancelButton.value?.focus();
  } else if (element.open) {
    element.close();
  }
}, { flush: "post" });
</script>

<template>
  <Teleport to="body">
    <dialog ref="dialog" class="confirmation-dialog" role="alertdialog"
      aria-labelledby="confirmation-title" :aria-describedby="confirmation?.detail ? 'confirmation-detail' : undefined"
      @cancel.prevent="confirmation?.answer(false)" @keydown.stop>
      <template v-if="confirmation">
        <h3 id="confirmation-title">{{ confirmation.title }}</h3>
        <p v-if="confirmation.detail" id="confirmation-detail">{{ confirmation.detail }}</p>
        <div class="confirmation-actions">
          <button ref="cancelButton" type="button" class="btn btn-ghost" autofocus @click="confirmation.answer(false)">{{ confirmation.cancelLabel ?? t("common.cancel") }}</button>
          <button type="button" class="btn" :class="confirmation.destructive ? 'btn-danger' : 'btn-primary'" @click="confirmation.answer(true)">{{ confirmation.confirmLabel }}</button>
        </div>
      </template>
    </dialog>
  </Teleport>
</template>

<style scoped>
.confirmation-dialog {
  box-sizing: border-box;
  width: min(360px, calc(100vw - 32px));
  max-height: calc(100vh - 32px);
  margin: auto;
  padding: 18px;
  color: var(--text-main);
  background: var(--surface-solid);
  border: 1px solid var(--border);
  border-radius: var(--control-radius);
  box-shadow: var(--shadow);
  overflow-wrap: anywhere;
}
.confirmation-dialog::backdrop { background: rgb(15 23 42 / 40%); }
.confirmation-dialog h3 { margin: 0; font-size: 16px; }
.confirmation-dialog p { margin: 10px 0 0; white-space: pre-wrap; font-size: 13px; color: var(--text-sub); }
.confirmation-actions { display: flex; justify-content: flex-end; gap: 8px; margin-top: 16px; }
</style>
