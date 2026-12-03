<script setup lang="ts">
import { onBeforeUnmount, watch } from "vue";
import type { Notice } from "../stores/adb";
import { useI18n } from "../i18n";

const props = withDefaults(
  defineProps<{
    notice: Notice | null;
    duration?: number;
  }>(),
  {
    duration: 4000,
  },
);

const emit = defineEmits<{
  close: [];
}>();
const { t } = useI18n();

let timer: number | null = null;

function clearTimer() {
  if (timer !== null) {
    window.clearTimeout(timer);
    timer = null;
  }
}

watch(
  () => props.notice,
  (value) => {
    clearTimer();
    if (!value) {
      return;
    }
    timer = window.setTimeout(() => {
      emit("close");
    }, props.duration);
  },
  { immediate: true },
);

onBeforeUnmount(() => {
  clearTimer();
});
</script>

<template>
  <Teleport to="body">
    <Transition name="toast-fade">
      <section v-if="notice" :class="['toast', `toast-${notice.type}`]" role="status" aria-live="polite">
        <span class="toast-message">{{ notice.message }}</span>
        <button class="toast-close" type="button" :aria-label="t('common.close')" @click="emit('close')">×</button>
      </section>
    </Transition>
  </Teleport>
</template>

<style scoped>
.toast {
  position: fixed;
  right: 14px;
  bottom: 14px;
  z-index: 999;
  box-sizing: border-box;
  max-width: min(calc(100vw - 28px), 360px);
  border-radius: var(--control-radius);
  padding: 8px 10px;
  border: 1px solid var(--border);
  background: var(--surface-solid);
  color: var(--text-main);
  box-shadow: var(--shadow);
  display: flex;
  align-items: center;
  gap: 8px;
  justify-content: space-between;
  backdrop-filter: blur(8px);
}

.toast-message {
  overflow-wrap: anywhere;
}

.toast-error {
  border-color: var(--danger-border);
}

.toast-close {
  border: 0;
  border-radius: var(--control-radius);
  background: color-mix(in srgb, currentColor 12%, transparent);
  color: inherit;
  display: grid;
  place-items: center;
  width: 24px;
  height: 24px;
  padding: 0;
  cursor: pointer;
  flex-shrink: 0;
}

.toast-fade-enter-active,
.toast-fade-leave-active {
  transition:
    opacity 0.2s ease,
    transform 0.2s ease;
}

.toast-fade-enter-from,
.toast-fade-leave-to {
  opacity: 0;
  transform: translateY(8px);
}
</style>
