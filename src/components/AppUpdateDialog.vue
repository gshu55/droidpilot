<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { useAppUpdate } from "../composables/useAppUpdate";
import { useI18n } from "../i18n";

defineEmits<{ exit: [] }>();
const { t } = useI18n();
const { state, busy, dismiss, install } = useAppUpdate();
const dialog = ref<HTMLDialogElement>();
const label = computed(() => {
  if (state.phase === "downloading") return t("about.downloadPercent", { percent: state.percent });
  if (state.phase === "installing") return t("about.phase.installing");
  return t(state.phase === "error" ? "about.retryInstall" : "about.downloadInstall");
});
const error = computed(() => {
  const code = ["download", "install", "busy", "missing"].includes(state.errorCode) ? state.errorCode : "unknown";
  return t(`about.updateError.${code}`);
});
onMounted(() => dialog.value?.showModal());
</script>

<template>
  <dialog ref="dialog" class="update-dialog" aria-labelledby="update-title" @cancel.prevent="dismiss" @keydown.stop>
    <template v-if="state.update">
      <h3 id="update-title">{{ t(state.update.required ? "about.requiredVersion" : "about.newVersion", {
        version: state.update.version, build: state.update.build,
      }) }}</h3>
      <p v-if="state.update.notes" class="update-notes">{{ state.update.notes }}</p>
      <p>{{ t("about.installPrompt") }}</p>
      <p v-if="state.phase === 'error'" role="alert">{{ error }}</p>
      <div class="actions">
        <button v-if="state.update.required" class="btn btn-ghost" :disabled="busy" @click="$emit('exit')">{{ t("about.exitApp") }}</button>
        <button v-else class="btn btn-ghost" :disabled="busy" autofocus @click="dismiss">{{ t("about.later") }}</button>
        <button class="btn btn-primary" :disabled="busy" aria-live="polite" @click="install">{{ label }}</button>
      </div>
    </template>
  </dialog>
</template>

<style scoped>
.update-dialog {
  box-sizing: border-box; width: min(420px, calc(100vw - 32px)); max-height: calc(100vh - 32px);
  margin: auto; padding: 20px; color: var(--text-main); background: var(--surface-solid);
  border: 1px solid var(--border); border-radius: var(--control-radius); box-shadow: var(--shadow);
  overflow-wrap: anywhere;
}
.update-dialog::backdrop { background: rgb(0 0 0 / 40%); }
h3 { margin: 0; font-size: 16px; }
p { margin: 12px 0 0; font-size: 13px; line-height: 1.6; color: var(--text-sub); }
.update-notes { white-space: pre-wrap; max-height: 40vh; overflow-y: auto; color: var(--text-main); }
[role="alert"] { color: var(--danger); }
.actions { display: flex; justify-content: flex-end; flex-wrap: wrap; gap: 8px; margin-top: 16px; }
</style>
