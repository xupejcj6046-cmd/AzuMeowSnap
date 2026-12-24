// AzuMeowSnap: series update check. It only reports that a newer release
// exists; the user downloads it from the Releases page (no in-app install).
import { invoke } from "@tauri-apps/api/core";

export type DownloadEvent =
  | { event: "Started"; data: { downloaded: number; contentLength?: number } }
  | { event: "Progress"; data: { chunkLength: number } }
  | { event: "Finished" };

type UpdateInfo = { currentVersion: string; latestVersion: string | null; hasUpdate: boolean };

export class Update {
  constructor(private readonly info: UpdateInfo) {}
  get version() { return this.info.latestVersion ?? ""; }
  get currentVersion() { return this.info.currentVersion; }
  get body(): string | undefined { return undefined; }

  async download(_onEvent: (event: DownloadEvent) => void) {
    throw new Error("Download the update from the Releases page.");
  }

  async install() {
    throw new Error("Download the update from the Releases page.");
  }

  async close() {}
}

export async function check(_options: { timeout: number }) {
  const info = await invoke<UpdateInfo>("azu_check_update");
  return info.hasUpdate ? new Update(info) : null;
}
