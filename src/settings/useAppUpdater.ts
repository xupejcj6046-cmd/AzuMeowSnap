import { useEffect, useRef, useState } from "react";
import { getVersion } from "@tauri-apps/api/app";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { relaunch } from "@tauri-apps/plugin-process";
import { check, confirmStarted, takeRolledBackNotice, type Update } from "./resumableUpdater";
import { api } from "../lib/ipc";

const UPDATE_CHECK_CACHE_MS = 6 * 60 * 60 * 1000;
const UPDATE_FAILURE_RETRY_MS = 5 * 60 * 1000;
// AzuMeowSnap: the version whose update did not start and was undone. Kept in
// this WebView's storage (not the settings file) so automatic checks do not
// offer that same version again after a restart; a press on "Check for
// Updates" still finds it and offers to try it again.
const FAILED_UPDATE_KEY = "azu-update-failed-version";

function storedFailedUpdate(): string | null {
  try { return typeof localStorage === "undefined" ? null : localStorage.getItem(FAILED_UPDATE_KEY); } catch { return null; }
}

function storeFailedUpdate(version: string) {
  try { if (typeof localStorage !== "undefined") localStorage.setItem(FAILED_UPDATE_KEY, version); } catch { /* Remembered for this session only. */ }
}

const sameVersion = (left: string | null, right: string | null) =>
  !!left && !!right && left.replace(/^v/, "") === right.replace(/^v/, "");

type UpdateDetails = {
  version: string;
  notes: string | null;
  /** Windows: download and install here; otherwise open the Releases page. */
  canInstall: boolean;
};

/** `manual`: this folder cannot update itself; the Releases page is the way. */
/** `disk`, `verify`: download failures that retrying the same way does not fix. */
type UpdateAction = "check" | "download" | "install" | "relaunch" | "open" | "manual" | "unsaved" | "disk" | "verify";

type UpdateState =
  | { kind: "idle" }
  | { kind: "checking" }
  | { kind: "upToDate" }
  /** `failedBefore`: this version already failed to start here and was undone. */
  | ({ kind: "available"; failedBefore?: boolean } & UpdateDetails)
  | ({ kind: "downloading"; downloaded: number; total?: number } & UpdateDetails)
  | ({ kind: "verifying" } & UpdateDetails)
  | ({ kind: "downloaded" } & UpdateDetails)
  | ({ kind: "installing"; isWindows: boolean } & UpdateDetails)
  | ({ kind: "readyToRestart" } & UpdateDetails)
  | ({ kind: "relaunching" } & UpdateDetails)
  | { kind: "rolledBack"; version: string }
  | ({ kind: "error"; action: UpdateAction; details?: UpdateDetails; downloaded?: number; total?: number });

function updateDetails(update: Update): UpdateDetails {
  return {
    version: update.version,
    notes: update.body?.trim() || null,
    canInstall: (update as { canInstall?: boolean }).canInstall === true,
  };
}

function isManual(error: unknown) {
  return error instanceof Error && error.name === "ManualUpdateError";
}

function isUnsaved(error: unknown) {
  return error instanceof Error && error.name === "UnsavedWorkError";
}

/** AzuMeowSnap: the native download error code (`disk`, `verify`, …), if any. */
function downloadFailure(error: unknown): "disk" | "verify" | null {
  const code = error instanceof Error ? error.message : "";
  return code === "disk" || code === "verify" ? code : null;
}

export function useAppUpdater() {
  const [currentVersion, setCurrentVersion] = useState("");
  const isWindows = /Windows/i.test(navigator.userAgent);
  const [isPortable, setIsPortable] = useState<boolean | null>(isWindows ? null : false);
  const [manualUpdates, setManualUpdates] = useState(/Linux/i.test(navigator.userAgent));
  const [platformResolved, setPlatformResolved] = useState(false);
  const lastAutoCheck = useRef<number | null>(null);
  const autoRetryAfter = useRef(UPDATE_CHECK_CACHE_MS);
  const [updateState, setUpdateState] = useState<UpdateState>({ kind: "idle" });
  const updateRef = useRef<Update | null>(null);
  const operationRef = useRef(false);
  const mountedRef = useRef(true);
  const failedUpdateRef = useRef<string | null>(storedFailedUpdate());

  const finishOperation = () => {
    operationRef.current = false;
    if (!mountedRef.current) {
      const update = updateRef.current;
      updateRef.current = null;
      if (update) void update.close().catch(() => {});
    }
  };

  useEffect(() => {
    let active = true;
    mountedRef.current = true;
    void api.platformCapabilities().then(caps => {
      if (active && typeof caps.manualUpdates === "boolean") {
        setManualUpdates(caps.manualUpdates);
        setPlatformResolved(true);
      }
    }).catch(() => {});
    void getVersion()
      .then((version) => {
        if (active) setCurrentVersion(version);
      })
      .catch(() => {});
    // AzuMeowSnap: this version is up, so the previous one kept by an update
    // can go; and say once if an update did not start and was undone.
    void confirmStarted().catch(() => {});
    void takeRolledBackNotice()
      .then((notice) => {
        if (!notice) return;
        failedUpdateRef.current = notice.version;
        storeFailedUpdate(notice.version);
        if (active) setUpdateState({ kind: "rolledBack", version: notice.version });
      })
      .catch(() => {});
    if (isWindows) {
      void api.isPortableBuild()
        .then((portable) => { if (active) setIsPortable(portable); })
        .catch(() => { if (active) setIsPortable(true); });
    }
    return () => {
      active = false;
      mountedRef.current = false;
      if (!operationRef.current) {
        const update = updateRef.current;
        updateRef.current = null;
        if (update) void update.close().catch(() => {});
      }
    };
  }, []);

  const checkForUpdates = async (automatic = false) => {
    // AzuMeowSnap: portable builds update themselves too (azu-update).
    if (manualUpdates) return;
    if (operationRef.current || !mountedRef.current) return;
    const cached = lastAutoCheck.current !== null &&
      Date.now() - lastAutoCheck.current < autoRetryAfter.current;
    if (automatic && (updateRef.current || cached)) return;
    lastAutoCheck.current = Date.now();
    autoRetryAfter.current = UPDATE_CHECK_CACHE_MS;
    operationRef.current = true;
    // AzuMeowSnap: an automatic check never hides "the update was undone".
    const show = (next: UpdateState) =>
      setUpdateState(current => automatic && current.kind === "rolledBack" ? current : next);
    show({ kind: "checking" });
    try {
      const previous = updateRef.current;
      updateRef.current = null;
      if (previous) await previous.close();

      const update = await check({ timeout: 15_000 });
      if (!update) {
        show({ kind: "upToDate" });
        return;
      }
      const details = updateDetails(update);
      const failedBefore = sameVersion(details.version, failedUpdateRef.current);
      if (failedBefore && automatic) {
        // The same version that just failed: no "update available" dot; About
        // keeps saying it was undone. Only a press on the button offers it again.
        setUpdateState({ kind: "rolledBack", version: details.version });
        return;
      }
      updateRef.current = update;
      setCurrentVersion(update.currentVersion);
      setUpdateState({ kind: "available", ...details, ...(failedBefore ? { failedBefore } : {}) });
    } catch {
      autoRetryAfter.current = UPDATE_FAILURE_RETRY_MS;
      show(automatic ? { kind: "idle" } : { kind: "error", action: "check" });
    } finally {
      finishOperation();
    }
  };

  const downloadUpdate = async () => {
    if (operationRef.current) return;
    const update = updateRef.current;
    if (!update) {
      setUpdateState({ kind: "error", action: "check" });
      return;
    }
    operationRef.current = true;
    const details = updateDetails(update);
    let downloaded = updateState.kind === "error" ? updateState.downloaded ?? 0 : 0;
    let total = updateState.kind === "error" ? updateState.total : undefined;
    setUpdateState({ kind: "downloading", downloaded, total, ...details });
    try {
      await update.download((event) => {
        if (event.event === "Started") {
          downloaded = event.data.downloaded;
          total = event.data.contentLength;
        } else if (event.event === "Progress") {
          downloaded += event.data.chunkLength;
        } else if (event.event === "Finished") {
          setUpdateState({ kind: "verifying", ...details });
          return;
        }
        setUpdateState({ kind: "downloading", downloaded, total, ...details });
      });
      setUpdateState({ kind: "downloaded", ...details });
    } catch (error) {
      if (isManual(error)) {
        setUpdateState({ kind: "error", action: "manual", details });
        return;
      }
      // Not enough space, or the file did not match the signed list: say which.
      const failure = downloadFailure(error);
      if (failure) {
        setUpdateState({ kind: "error", action: failure, details });
        return;
      }
      // Only native cache metadata establishes resumable progress. Signature
      // failures and invalidated artifacts return zero, never an install action.
      const partial = error as { downloaded?: unknown; total?: unknown } | null;
      downloaded = typeof partial?.downloaded === "number" && Number.isFinite(partial.downloaded)
        ? Math.max(0, partial.downloaded) : 0;
      total = typeof partial?.total === "number" && partial.total > 0 ? partial.total : undefined;
      setUpdateState({ kind: "error", action: "download", details, downloaded, total });
    } finally {
      finishOperation();
    }
  };

  const installUpdate = async () => {
    if (operationRef.current) return;
    const update = updateRef.current;
    if (!update) {
      setUpdateState({ kind: "error", action: "check" });
      return;
    }
    operationRef.current = true;
    const details = updateDetails(update);
    setUpdateState({ kind: "installing", isWindows, ...details });
    try {
      await update.install();
      if (!isWindows) setUpdateState({ kind: "readyToRestart", ...details });
    } catch (error) {
      // "unsaved": the download is still ready, install again once the windows are closed.
      // Any other failure used the download up: retrying checks again.
      setUpdateState({ kind: "error", action: isManual(error) ? "manual" : isUnsaved(error) ? "unsaved" : "install", details });
    } finally {
      finishOperation();
    }
  };

  const restartUpdatedApp = async () => {
    if (operationRef.current) return;
    const details = stateDetails(updateState);
    if (!details) return;
    operationRef.current = true;
    setUpdateState({ kind: "relaunching", ...details });
    try {
      await relaunch();
    } catch {
      setUpdateState({ kind: "error", action: "relaunch", details });
    } finally {
      finishOperation();
    }
  };

  const openRecoveryPage = async () => {
    if (operationRef.current) return;
    operationRef.current = true;
    const details = stateDetails(updateState);
    try {
      await api.openReleasePage();
    } catch {
      setUpdateState({ kind: "error", action: "open", details: details ?? undefined });
    } finally {
      finishOperation();
    }
  };

  const checkRef = useRef(checkForUpdates);
  checkRef.current = checkForUpdates;
  useEffect(() => {
    if (!platformResolved || manualUpdates) return;
    let active = true;
    let stop: (() => void) | undefined;
    const nativeWindow = getCurrentWindow();
    const checkVisiblePanel = async () => {
      try {
        if (active && await nativeWindow.isVisible() && active) await checkRef.current(true);
      } catch { /* Visibility failures must not trigger a network request. */ }
    };
    void nativeWindow.onFocusChanged(event => {
      if (event.payload) void checkVisiblePanel();
    }).then(unlisten => { if (active) stop = unlisten; else unlisten(); }).catch(() => {});
    void checkVisiblePanel();
    return () => { active = false; stop?.(); };
  }, [platformResolved, manualUpdates]);

  return { currentVersion, isWindows, isPortable, manualUpdates, updateState,
    hasUpdate: stateDetails(updateState) !== null,
    checkForUpdates, downloadUpdate, installUpdate, restartUpdatedApp, openRecoveryPage };
}

export function stateDetails(state: UpdateState): UpdateDetails | null {
  switch (state.kind) {
    case "available":
    case "downloading":
    case "verifying":
    case "downloaded":
    case "installing":
    case "readyToRestart":
    case "relaunching":
      return { version: state.version, notes: state.notes, canInstall: state.canInstall };
    case "error":
      return state.details ?? null;
    default:
      return null;
  }
}


export type AppUpdater = ReturnType<typeof useAppUpdater>;
