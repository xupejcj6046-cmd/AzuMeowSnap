// AzuMeowSnap: settings export / import (series rule). The upload key is
// never written to the file; it stays in Windows Credential Manager.
import { useEffect, useRef, useState } from "react";
import { api, type AzuSettingsTransferDto } from "../lib/ipc";
import { t } from "../i18n";
import { AzuInfoTip } from "./AzuGuide";

function message(error: unknown): string {
  return typeof error === "string" ? error : String(error);
}

export function AzuSettingsTransfer() {
  const [status, setStatus] = useState<AzuSettingsTransferDto | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const mounted = useRef(false);

  useEffect(() => {
    mounted.current = true;
    api.azuSettingsTransferStatus()
      .then((next) => { if (mounted.current) setStatus(next); })
      .catch((e) => { if (mounted.current) setError(message(e)); });
    return () => { mounted.current = false; };
  }, []);

  // A ref, not the busy state: two clicks before the next render must still
  // open only one file dialog.
  const running = useRef(false);
  const run = async (action: () => Promise<AzuSettingsTransferDto>) => {
    if (running.current) return;
    running.current = true;
    setBusy(true);
    setError(null);
    // The message of the last action must not stay next to this one's result
    setStatus((previous) => previous && { ...previous, message: null });
    try {
      const next = await action();
      if (mounted.current) setStatus(next);
    } catch (e) {
      if (mounted.current) setError(message(e));
    } finally {
      running.current = false;
      if (mounted.current) setBusy(false);
    }
  };

  return (
    <>
      <div className="kiri-settings-section__heading">
        <div>
          <h2>{t("Export and import settings")}<AzuInfoTip text="Saves your settings to one file, so you can import them on another computer. The upload key is never put in the file." /></h2>
        </div>
      </div>
      <div className="kiri-settings-group">
        <div className="kiri-settings-card kiri-dock-row">
          <div className="kiri-dock-copy">
            <strong>{t("Settings file")}</strong>
            <span>{t("Language, shortcuts, annotation styles and upload options. The upload key is never included.")}</span>
          </div>
          <div className="kiri-storage-actions">
            <button type="button" className="kiri-button kiri-button--secondary" disabled={busy}
              onClick={() => void run(api.azuExportSettings)}>{t("Export Settings…")}</button>
            <button type="button" className="kiri-button kiri-button--secondary" disabled={busy}
              onClick={() => void run(api.azuImportSettings)}>{t("Import Settings…")}</button>
          </div>
        </div>
        {status?.backupSavedAt && (
          <div className="kiri-settings-card kiri-dock-row">
            <div className="kiri-dock-copy">
              <strong>{t("Settings before the last import")}</strong>
              <span>{status.backupSavedAt.slice(0, 19).replace("T", " ")}</span>
            </div>
            <div className="kiri-storage-actions">
              <button type="button" className="kiri-button kiri-button--secondary" disabled={busy}
                onClick={() => void run(api.azuRestoreSettingsBackup)}>{t("Restore Settings Before Import")}</button>
            </div>
          </div>
        )}
      </div>
      {status?.message && <div className="kiri-settings-alert" role="status" style={{ whiteSpace: "pre-line" }}>{status.message}</div>}
      {error && <div className="kiri-settings-alert kiri-settings-alert--error" role="alert"
        style={{ whiteSpace: "pre-line" }}>{error}</div>}
    </>
  );
}
