<script setup lang="ts">
import { getTauriVersion } from "@tauri-apps/api/app";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { computed, onMounted, ref } from "vue";
import { useI18n } from "../i18n";
import { useAppUpdate } from "../composables/useAppUpdate";
import { useAdbStore } from "../stores/adb";

const { t } = useI18n();
const { state, busy, percent, checkAndInstall } = useAppUpdate();
const appVersion = ref(__APP_VERSION__);
const tauriVersion = ref("");
const adbStore = useAdbStore();
const desktop = isTauri();
const repository = "https://github.com/gshu55/droidpilot";
const errorMessage = computed(() => t(`about.updateError.${["check", "timeout", "download", "signature", "install", "busy", "missing"].includes(state.errorCode) ? state.errorCode : "unknown"}`));
const buttonLabel = computed(() => {
  if (state.phase === "downloading" && percent.value !== null) {
    return t("about.downloadPercent", { percent: percent.value });
  }
  return busy.value ? t(`about.phase.${state.phase}`) : t("about.checkUpdate");
});

async function visit(path = "") {
  try { await openUrl(`${repository}${path}`); }
  catch { adbStore.setNotice("error", t("about.linkError")); }
}

async function updateApp() {
  if (busy.value) return;
  await checkAndInstall();
  if (state.phase === "error") adbStore.setNotice("error", errorMessage.value);
  if (state.phase === "current") adbStore.setNotice("success", t("about.phase.current"));
}

onMounted(async () => {
  if (!desktop) return;
  const [app, tauri] = await Promise.allSettled([invoke<string>("get_cargo_package_version"), getTauriVersion()]);
  if (app.status === "fulfilled" && app.value.trim()) appVersion.value = app.value;
  if (tauri.status === "fulfilled") tauriVersion.value = tauri.value;
});
</script>

<template>
  <section class="card panel about-page" :aria-label="t('common.about')">
    <header class="product-header">
      <div class="product-mark" aria-hidden="true">
        <svg viewBox="0 0 40 40" fill="none"><rect x="11" y="5" width="18" height="30" rx="5"/><path d="M17 10h6M18 30h4M6 16l-4 4 4 4m28-8 4 4-4 4"/></svg>
      </div>
      <div class="product-heading">
        <div class="product-title"><h1>DroidPilot</h1><span class="version-tag">v{{ appVersion }}</span></div>
        <p>{{ t("about.subtitle") }}</p>
      </div>
    </header>

    <article class="update-panel" :class="{ 'has-update': state.update, 'has-error': state.phase === 'error' }" :aria-busy="busy">
      <div class="update-top">
        <h2>{{ t("about.softwareUpdate") }}</h2>
        <button type="button" class="primary-action" :disabled="!desktop || busy" aria-live="polite" @click="updateApp">
          <svg v-if="state.phase === 'checking'" class="spinner" viewBox="0 0 24 24" aria-hidden="true"><path d="M20 12a8 8 0 1 1-2.3-5.7M20 4v5h-5"/></svg>
          {{ buttonLabel }}
        </button>
      </div>
      <p v-if="!desktop" class="desktop-only">{{ t('about.desktopOnly') }}</p>
    </article>

    <nav class="project-links" :aria-label="t('about.projectLinks')">
      <button type="button" @click="visit()"><span>{{ t('about.sourceCode') }}</span><span aria-hidden="true">↗</span></button>
      <button type="button" @click="visit('/issues')"><span>{{ t('about.feedback') }}</span><span aria-hidden="true">↗</span></button>
    </nav>
    <div class="about-details">
      <section class="info-section"><h3>{{ t('about.privacy') }}</h3><p>{{ t('about.privacySummary') }}</p></section>
      <details class="info-section"><summary>{{ t('about.statement') }}</summary><p>{{ t('about.usageSummary') }}</p></details>
      <details class="info-section"><summary>{{ t('about.oss') }}</summary><p>{{ t('about.ossSummary') }}</p></details>
    </div>
    <footer class="technical-footer"><span>{{ t('about.runtimeLocal') }}</span><span v-if="tauriVersion">Tauri {{ tauriVersion }}</span><span>scrcpy 4.1</span></footer>
  </section>
</template>

<style scoped>
.about-page { box-sizing: border-box; width: 100%; min-width: 0; color: var(--text-main); }
.product-header { display: flex; align-items: center; gap: 16px; padding: 12px 0 24px; }
.product-mark { display: grid; place-items: center; width: 60px; height: 60px; flex: 0 0 auto; border-radius: 16px; background: var(--primary-soft); color: var(--primary); border: 1px solid var(--primary-border); }
.product-mark svg { width: 38px; stroke: currentColor; stroke-width: 1.7; stroke-linecap: round; stroke-linejoin: round; }
.product-heading { min-width: 0; }
.product-title { display: flex; flex-wrap: wrap; align-items: center; gap: 10px; }
.product-title h1 { margin: 0; font-size: 25px; font-weight: 650; letter-spacing: -.8px; line-height: 1.3; }
.version-tag { font: 11px var(--font-code); border: 1px solid var(--border); border-radius: 5px; padding: 3px 7px; color: var(--text-sub); }
.product-heading p { margin: 6px 0 0; font-size: 12px; color: var(--text-sub); line-height: 1.6; }
.update-panel { border: 1px solid var(--border); border-radius: 12px; overflow: hidden; background: var(--surface-solid); }
.update-panel.has-update { border-color: var(--primary-border); }
.update-panel.has-error { border-color: var(--danger-border); }
.update-top { padding: 16px; display: flex; flex-wrap: wrap; justify-content: space-between; gap: 12px; align-items: center; }
.update-top h2 { margin: 0; font-size: 17px; line-height: 1.4; font-weight: 600; }
.desktop-only { margin: 0; padding: 0 16px 12px; font-size: 12px; color: var(--text-sub); }
button { font-family: inherit; cursor: pointer; }
.primary-action { min-height: 36px; padding: 8px 13px; font-size: 12px; font-weight: 600; border-radius: 7px; display: inline-flex; align-items: center; justify-content: center; gap: 6px; }
.primary-action { background: var(--primary); color: var(--primary-contrast); border: 1px solid var(--primary); }
.primary-action:hover:not(:disabled) { background: var(--primary-hover); }
button:disabled { opacity: .55; cursor: not-allowed; }
button:focus-visible, summary:focus-visible { outline: 2px solid var(--primary); outline-offset: 3px; }
.project-links { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; margin: 16px 0 20px; }
.project-links button { display: flex; align-items: center; justify-content: space-between; padding: 12px 14px; border: 1px solid var(--border); border-radius: 8px; color: var(--text-main); background: transparent; font-size: 12px; }
.project-links button:hover { background: var(--surface-alt); border-color: var(--primary-border); }
.project-links button span:last-child { color: var(--text-sub); }
.info-section { padding: 13px 0; border-top: 1px solid var(--border); }
.info-section h3, .info-section summary { margin: 0; font-size: 12px; font-weight: 600; }
.info-section summary { cursor: pointer; }
.info-section p { margin: 8px 0 0; font-size: 12px; color: var(--text-sub); line-height: 1.8; }
.technical-footer { display: flex; flex-wrap: wrap; gap: 6px 16px; border-top: 1px solid var(--border); padding-top: 14px; margin-top: 4px; font-size: 10px; color: var(--text-muted); }
.spinner { width: 14px; height: 14px; fill: none; stroke: currentColor; stroke-width: 2; animation: spin 1s linear infinite; }
@keyframes spin { to { transform: rotate(360deg); } }
@media (prefers-reduced-motion: reduce) { .spinner { animation: none; } }
@media (max-width: 650px) { .product-title h1 { font-size: 22px; } }
</style>
