<script setup lang="ts">
import { computed, markRaw, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import { createWorkspaceEvents, type WorkspaceView } from "../composables/workspaceEvents";
import { useI18n } from "../i18n";
import { useConfirmation } from "../composables/useConfirmation";
import { useAdbStore } from "../stores/adb";
import { deviceName } from "../utils/deviceRoster";
import MirrorPage from "./MirrorPage.vue";

const store = useAdbStore();
const { t } = useI18n();
const confirm = useConfirmation();
const events = markRaw(createWorkspaceEvents(() => store.selectedSerial));
const opened = ref<string[]>([]);
const views = reactive(new Map<string, WorkspaceView>());
const pair = ref<string[]>([]);
const serials = computed(() => !store.selectedSerial || views.get("")?.hasTools ? ["", ...opened.value] : opened.value);

watch(() => store.selectedSerial, serial => {
  if (serial && !opened.value.includes(serial)) opened.value.push(serial);
  if (!pair.value.includes(serial)) pair.value = [];
}, { immediate: true, flush: "sync" });

function label(serial: string) {
  const device = store.devices.find(item => item.serial === serial);
  return device ? deviceName(device) : serial || t("workspace.local");
}

function canCompare(serial: string) {
  return serial !== store.selectedSerial && views.get(serial)?.mirroring && views.get(store.selectedSerial)?.mirroring;
}

function compare(serial: string) {
  if (canCompare(serial)) pair.value = [store.selectedSerial, serial];
}

function updateView(serial: string, view: WorkspaceView) {
  const previous = views.get(serial);
  views.set(serial, view);
  if (pair.value.includes(serial) && (!view.mirroring || (previous?.viewingMirror && !view.viewingMirror))) pair.value = [];
}

async function closeWorkspace(serial: string) {
  const canClose = () => opened.value.includes(serial) && !views.get(serial)?.busy;
  if (!canClose()) return;
  if (views.get(serial)?.hasTools && !await confirm({
    title: t("workspace.closeTitle", { device: label(serial) }),
    detail: t("workspace.closeDetail"),
    confirmLabel: t("common.close"),
  }, canClose)) return;
  if (!canClose()) return;
  if (pair.value.includes(serial)) pair.value = [];
  if (store.selectedSerial === serial) store.selectDevice("");
  opened.value = opened.value.filter(item => item !== serial);
  views.delete(serial);
}

onMounted(() => { void events.start().catch(error => store.setNotice("error", String(error))); });
onBeforeUnmount(events.dispose);
</script>

<template>
  <div class="device-workspace">
    <nav v-if="opened.length" class="workspace-bar" :aria-label="t('workspace.devices')">
      <div class="workspace-list">
        <div v-for="serial in serials" :key="serial" class="workspace-chip" :class="{ current: serial === store.selectedSerial }">
          <button type="button" :aria-pressed="serial === store.selectedSerial" :title="serial || t('workspace.local')" @click="store.selectDevice(serial)">
            <span v-if="views.get(serial)?.mirroring" class="live-dot" :aria-label="t('workspace.live')">●</span>
            <span class="chip-name">{{ label(serial) }}</span>
            <small v-if="serial && !store.devices.some(item => item.serial === serial && item.status === 'device')">{{ t('workspace.unavailable') }}</small>
          </button>
          <button v-if="!pair.length && canCompare(serial)" class="compare-btn" type="button" :aria-label="t('workspace.compareWith', { device: label(serial) })" @click="compare(serial)">{{ t('workspace.compare') }}</button>
          <button v-if="serial" type="button" class="close-btn" :disabled="views.get(serial)?.busy" :aria-label="t('workspace.close', { device: label(serial) })" :title="t('workspace.close', { device: label(serial) })" @click="closeWorkspace(serial)">×</button>
        </div>
      </div>
      <button v-if="pair.length" type="button" class="exit-compare" @click="pair = []">{{ t('workspace.exitCompare') }}</button>
    </nav>
    <div class="workspace-panes">
      <section v-for="serial in serials" v-show="serial === store.selectedSerial || pair.includes(serial)" :key="serial" class="workspace-pane" :style="{ order: pair.indexOf(serial) }" :aria-label="label(serial)">
        <header v-if="pair.includes(serial)" class="pane-heading" :class="{ controlling: store.selectedSerial === serial }">
          <strong :title="serial">{{ label(serial) }}</strong>
          <span>{{ t(store.selectedSerial === serial ? 'workspace.controlling' : 'workspace.viewOnly') }}</span>
        </header>
        <div class="pane-body">
          <div class="pane-content" :inert="store.selectedSerial !== serial">
            <MirrorPage :serial="serial" :events="events" :comparing="pair.includes(serial)" @view="updateView(serial, $event)" />
          </div>
          <button v-if="pair.includes(serial) && store.selectedSerial !== serial" class="take-control" type="button" :aria-label="t('workspace.take', { device: label(serial) })" @click="store.selectDevice(serial)"><span>{{ t('workspace.switchControl') }}</span></button>
        </div>
      </section>
    </div>
  </div>
</template>

<style scoped>
.device-workspace, .workspace-pane { display: flex; flex-direction: column; min-width: 0; min-height: 0; }
.device-workspace { height: 100%; width: 100%; }
.workspace-bar, .workspace-list, .workspace-chip, .workspace-chip button, .pane-heading { display: flex; align-items: center; }
.workspace-bar { gap: 8px; padding: 4px 8px; border-bottom: 1px solid var(--border); background: var(--surface-alt); }
.workspace-list { gap: 5px; min-width: 0; overflow-x: auto; }
.workspace-chip { flex: none; border: 1px solid var(--border); border-radius: 6px; background: var(--surface-solid); }
.workspace-chip.current { background: var(--primary-soft); border-color: var(--primary-border); }
.workspace-bar button { padding: 4px 7px; border: 0; border-radius: 5px; background: transparent; color: var(--control-text); cursor: pointer; font: inherit; font-size: 12px; white-space: nowrap; gap: 5px; }
.workspace-bar button:disabled { opacity: .4; cursor: default; }
.workspace-bar button:hover:not(:disabled) { color: var(--primary); }
.workspace-bar button:focus-visible, .take-control:focus-visible { box-shadow: inset 0 0 0 2px var(--primary); }
.workspace-chip.current .chip-name, .workspace-chip .compare-btn { color: var(--primary); }
.chip-name, .pane-heading strong { overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
.chip-name { max-width: 25ch; }
.live-dot { font-size: 9px; color: var(--success); }
.exit-compare { margin-left: auto; }
.workspace-panes { display: flex; flex: 1; min-height: 0; }
.workspace-pane { flex: 1 1 0; }
.pane-heading { justify-content: space-between; gap: 8px; padding: 5px 10px; color: var(--text-sub); background: var(--surface-alt); border-bottom: 2px solid var(--border); font-size: 12px; }
.pane-heading.controlling { color: var(--primary); border-color: var(--primary); }
.pane-heading span { white-space: nowrap; }
.pane-body { position: relative; flex: 1; min-height: 0; }
.pane-content, .take-control { position: absolute; inset: 0; }
.take-control { width: 100%; height: 100%; border: none; background: transparent; cursor: pointer; display: flex; align-items: end; justify-content: center; padding: 12px; }
.take-control span { color: var(--text-main); background: var(--surface-solid); border: 1px solid var(--border); border-radius: 5px; padding: 4px 10px; }
@media (max-width: 620px) {
  .workspace-panes { flex-direction: column; }
}
</style>
