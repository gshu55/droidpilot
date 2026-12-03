import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWebview, type DragDropEvent } from "@tauri-apps/api/webview";

export interface ScrcpyFramePayload {
  sessionId: number; pts: number; keyFrame: boolean; config: boolean; data: string; width?: number; height?: number;
}
export interface ScrcpyStatusPayload { sessionId: number; status: string; message: string }
export interface TransferProgressPayload {
  serial: string; direction: "push" | "pull"; localPath: string; remotePath: string;
  percent: number | null; message: string; done: boolean; success: boolean | null;
}
export interface TerminalOutputPayload { sessionId: number; dataBase64: string }
export interface TerminalExitPayload { sessionId: number; code: number | null; message: string }

export interface WorkspaceView { mirroring: boolean; viewingMirror: boolean; busy: boolean; hasTools: boolean }

export function createWorkspaceEvents(focus: () => string) {
  const mirrors = new Map<number, {
    frame: (packet: ScrcpyFramePayload) => void; status: (event: ScrcpyStatusPayload) => void;
    clipboard: (sessionId: number, text: string) => Promise<void>; acceptsClipboard: (sessionId: number) => boolean;
  }>();
  const terminals = new Map<number, { output: (event: TerminalOutputPayload) => void; exit: (event: TerminalExitPayload) => void }>();
  const devices = new Map<string, { progress: (event: TransferProgressPayload) => void; drop: (event: DragDropEvent) => void }>();
  const cleanup: UnlistenFn[] = [];
  let pending: Promise<void> | undefined;
  let generation = 0;
  let clipboardQueue = Promise.resolve();
  let dragOwner: string | undefined;

  function disconnect() {
    generation++;
    dragOwner = undefined;
    cleanup.splice(0).forEach(stop => stop());
    pending = undefined;
  }

  function start() {
    if (pending) return pending;
    const token = generation;
    const keep = async (subscription: Promise<UnlistenFn>) => {
      const stop = await subscription;
      if (token === generation) cleanup.push(stop); else stop();
    };
    pending = Promise.resolve().then(() => Promise.all([
      keep(listen<ScrcpyFramePayload>("scrcpy://frame", ({ payload }) => mirrors.get(payload.sessionId)?.frame(payload))),
      keep(listen<ScrcpyStatusPayload>("scrcpy://status", ({ payload }) => mirrors.get(payload.sessionId)?.status(payload))),
      keep(listen<{sessionId: number; text: string}>("scrcpy://clipboard", ({ payload }) => {
        const owner = mirrors.get(payload.sessionId);
        if (!owner?.acceptsClipboard(payload.sessionId)) return;
        clipboardQueue = clipboardQueue.then(async () => {
          if (mirrors.get(payload.sessionId) === owner && owner.acceptsClipboard(payload.sessionId)) {
            await owner.clipboard(payload.sessionId, payload.text);
          }
        }).catch(error => console.warn("Clipboard sync failed", error));
      })),
      keep(listen<TerminalOutputPayload>("terminal-output", ({ payload }) => terminals.get(payload.sessionId)?.output(payload))),
      keep(listen<TerminalExitPayload>("terminal-exit", ({ payload }) => terminals.get(payload.sessionId)?.exit(payload))),
      keep(listen<TransferProgressPayload>("adb://transfer-progress", ({ payload }) => devices.get(payload.serial)?.progress(payload))),
      keep(getCurrentWebview().onDragDropEvent(({ payload }) => {
        const current = focus();
        if (payload.type === "enter") dragOwner = current;
        if (dragOwner === undefined || current === dragOwner) devices.get(current)?.drop(payload);
        if (payload.type === "drop" || payload.type === "leave") dragOwner = undefined;
      })),
    ])).then(() => {}).catch(error => {
      if (generation === token) disconnect();
      throw error;
    });
    return pending;
  }

  return { mirrors, terminals, devices, start, dispose() { disconnect(); mirrors.clear(); terminals.clear(); devices.clear(); } };
}

export type WorkspaceEvents = ReturnType<typeof createWorkspaceEvents>;
