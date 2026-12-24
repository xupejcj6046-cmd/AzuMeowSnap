// AzuMeowSnap updates. On Windows the native side uses the series one-click
// update (azu-update): a signed update list is read first and only its notes
// are shown; files are downloaded only after the user asks, checked against the
// list, and swapped in by a helper after Kiri closes. Elsewhere a newer release
// is only announced and the user downloads it from the Releases page.
import { Channel, invoke } from "@tauri-apps/api/core";

export type DownloadEvent =
  | { event: "Started"; data: { downloaded: number; contentLength?: number } }
  | { event: "Progress"; data: { chunkLength: number } }
  | { event: "Finished" };

type UpdateInfo = {
  currentVersion: string;
  latestVersion: string | null;
  hasUpdate: boolean;
  notes?: string | null;
  canInstall?: boolean;
};

type Progress = { downloaded: number; total: number };

/** The folder cannot update itself (read-only, locked, renamed program, or not Windows). */
export class ManualUpdateError extends Error {
  constructor() {
    super("Download the update from the Releases page.");
    this.name = "ManualUpdateError";
  }
}

/** An editor, a viewer, a capture or a recording may hold unsaved work: finish those first. */
export class UnsavedWorkError extends Error {
  constructor() {
    super("Finish the open editor, viewer, capture or recording first.");
    this.name = "UnsavedWorkError";
  }
}

/** An error code from the native side, or the error itself. */
function nativeError(error: unknown): Error {
  if (error === "manual") return new ManualUpdateError();
  if (error === "editor") return new UnsavedWorkError();
  return new Error(String(error));
}

export class Update {
  constructor(private readonly info: UpdateInfo) {}
  get version() { return this.info.latestVersion ?? ""; }
  get currentVersion() { return this.info.currentVersion; }
  get body(): string | undefined { return this.info.notes ?? undefined; }
  get canInstall() { return this.info.canInstall === true; }

  async download(onEvent: (event: DownloadEvent) => void) {
    if (!this.canInstall) throw new ManualUpdateError();
    const channel = new Channel<Progress>();
    let started = false;
    let last = 0;
    channel.onmessage = ({ downloaded, total }) => {
      if (!started) {
        started = true;
        onEvent({ event: "Started", data: { downloaded: 0, contentLength: total || undefined } });
      }
      if (downloaded > last) onEvent({ event: "Progress", data: { chunkLength: downloaded - last } });
      last = Math.max(last, downloaded);
    };
    try {
      await invoke<void>("azu_update_download", { onEvent: channel });
    } catch (error) {
      throw nativeError(error);
    }
    onEvent({ event: "Finished" });
  }

  /** Kiri closes right after this resolves; the new version starts by itself. */
  async install() {
    if (!this.canInstall) throw new ManualUpdateError();
    try {
      await invoke<void>("azu_update_install");
    } catch (error) {
      throw nativeError(error);
    }
  }

  /** Stops a download that is still running. */
  async close() {
    await invoke<void>("azu_update_cancel");
  }
}

export async function check(_options: { timeout: number }) {
  const info = await invoke<UpdateInfo>("azu_check_update");
  return info.hasUpdate ? new Update(info) : null;
}

/** Once after start: the update to `version` did not start and the previous version is back. */
export async function takeRolledBackNotice() {
  return invoke<{ version: string; reason: string } | null>("azu_update_notice");
}

/** This version started fine: the previous version's backup can go. */
export async function confirmStarted() {
  await invoke<void>("azu_update_confirm");
}
