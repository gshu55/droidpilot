import { Channel, invoke } from "@tauri-apps/api/core";
import { computed, reactive, readonly } from "vue";

type Phase = "idle" | "checking" | "no_release" | "current" | "available" | "downloading" | "installing" | "error";
interface Offer { status: "available"; version: string; build: number; notes: string; required: boolean }
type Check = Offer | { status: "no_release" | "current" };
interface Progress { phase: "downloading" | "installing"; percent: number }

// An update remains visible if the user changes tabs while the check runs.
const state = reactive({
  phase: "idle" as Phase, update: null as Offer | null, percent: 0, errorCode: "",
});
const busy = computed(() => ["checking", "downloading", "installing"].includes(state.phase));

function fail(error: unknown) {
  state.errorCode = (error as { code?: string } | null)?.code || "unknown";
  state.phase = "error";
}

async function check() {
  if (busy.value || state.update?.required) return;
  state.phase = "checking";
  state.update = null;
  state.errorCode = "";
  try {
    const result = await invoke<Check>("app_update_check");
    state.update = result.status === "available" ? result : null;
    state.phase = result.status;
  } catch (error) { fail(error); }
}

function dismiss() {
  if (busy.value || state.update?.required) return;
  state.update = null;
  state.phase = "idle";
  state.errorCode = "";
}

async function install() {
  if (busy.value || !state.update) return;
  state.phase = "downloading";
  state.percent = 0;
  state.errorCode = "";
  const progress = new Channel<Progress>();
  let receiving = true;
  progress.onmessage = (event) => {
    if (!receiving) return;
    state.phase = event.phase;
    state.percent = event.percent;
  };
  try {
    await invoke("app_update_install", { progress });
    state.phase = "installing";
  } catch (error) { fail(error); }
  finally { receiving = false; }
}

export function useAppUpdate() {
  return { state: readonly(state), busy, check, install, dismiss };
}
