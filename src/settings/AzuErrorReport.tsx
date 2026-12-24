// AzuMeowSnap: error reports (series rule 5). The choice lives in
// %LOCALAPPDATA%, not in the settings file, so it is never exported.
import { useEffect, useRef, useState } from "react";
import { api, type AzuReportDto, type AzuReportMode } from "../lib/ipc";
import { t } from "../i18n";
import { AzuInfoTip } from "./AzuGuide";

function message(error: unknown): string {
  return typeof error === "string" ? error : String(error);
}

const MODES: { value: AzuReportMode; label: string }[] = [
  { value: "ask", label: "Ask me every time" },
  { value: "auto", label: "Send automatically" },
  { value: "never", label: "Don't send" },
];

export function AzuErrorReport() {
  const [status, setStatus] = useState<AzuReportDto | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const mounted = useRef(false);

  useEffect(() => {
    mounted.current = true;
    const load = () => api.azuReportStatus()
      .then((next) => { if (mounted.current) setStatus(next); })
      .catch((e) => { if (mounted.current) setError(message(e)); });
    void load();
    // The next-start question (or another copy) may change the stored choice
    // after this page was opened: read it again when the window comes back.
    const onVisible = () => { if (document.visibilityState === "visible") void load(); };
    window.addEventListener("focus", load);
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      mounted.current = false;
      window.removeEventListener("focus", load);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, []);

  const run = async (action: () => Promise<AzuReportDto | void>) => {
    setBusy(true);
    setError(null);
    try {
      const next = await action();
      if (next && mounted.current) setStatus(next);
    } catch (e) {
      if (mounted.current) setError(message(e));
    } finally {
      if (mounted.current) setBusy(false);
    }
  };

  return (
    <>
      <div className="kiri-settings-section__heading">
        <div>
          <h2>{t("Error reports")}<AzuInfoTip text="Whether to send the author a short note when the program fails. File names and pictures are never sent." /></h2>
        </div>
      </div>
      <div className="kiri-settings-group">
        <div className="kiri-settings-card kiri-dock-row">
          <div className="kiri-dock-copy">
            <strong>{t("When something goes wrong")}</strong>
            <span>{status?.privacy ?? ""}</span>
          </div>
          <select
            className="azu-select"
            aria-label={t("When something goes wrong")}
            disabled={busy || !status}
            value={status?.mode ?? "ask"}
            onChange={(e) => void run(() => api.azuReportSetMode(e.target.value as AzuReportMode))}
          >
            {MODES.map((m) => (
              <option key={m.value} value={m.value}>{t(m.label)}</option>
            ))}
          </select>
        </div>
        <div className="kiri-settings-card kiri-dock-row">
          <div className="kiri-dock-copy">
            <strong>{t("Report a problem")}</strong>
            <span>{t("Opens a new GitHub issue with the program, version and last error filled in. To attach the full log, read it first and paste it yourself.")}</span>
          </div>
          <div className="kiri-storage-actions">
            <button type="button" className="kiri-button kiri-button--secondary" disabled={busy}
              onClick={() => void run(api.azuReportOpenLogs)}>{t("Open log folder")}</button>
            <button type="button" className="kiri-button kiri-button--secondary" disabled={busy}
              onClick={() => void run(api.azuReportOpenIssue)}>{t("Report a problem")}</button>
          </div>
        </div>
        <div className="kiri-settings-card kiri-dock-row">
          <div className="kiri-dock-copy">
            <span>{t("This choice stays on this Windows account only: it is not exported with the settings. Choosing Don't send also clears reports waiting to be sent.")}</span>
          </div>
        </div>
      </div>
      {error && <div className="kiri-settings-alert kiri-settings-alert--error" role="alert">{error}</div>}
    </>
  );
}
