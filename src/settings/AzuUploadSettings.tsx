// AzuMeowSnap: azu-cat upload settings and one-click registration / reset.
import { useCallback, useEffect, useRef, useState } from "react";
import {
  api,
  type AzuCopyKind,
  type AzuRegistrationStatusDto,
  type AzuUploadSettingsDto,
} from "../lib/ipc";
import { t } from "../i18n";
import { AzuInfoTip } from "./AzuGuide";

const HOLD_LABELS: Record<string, string> = {
  "1h": "1 hour", "6h": "6 hours", "1d": "1 day", "3d": "3 days", "7d": "7 days",
  "14d": "14 days", "30d": "30 days", "90d": "90 days", "180d": "180 days",
  "365d": "365 days", keep: "Keep forever",
};
const COPY_LABELS: Record<AzuCopyKind, string> = {
  url: "Direct image link",
  bbcode: "Bahamut BBCode",
  page: "File page link",
};

function message(error: unknown): string {
  return typeof error === "string" ? error : String(error);
}

export function AzuUploadSettings() {
  const [upload, setUpload] = useState<AzuUploadSettingsDto | null>(null);
  const [registration, setRegistration] = useState<AzuRegistrationStatusDto | null>(null);
  const [keyInput, setKeyInput] = useState("");
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const mounted = useRef(false);

  const load = useCallback(async () => {
    try {
      const [nextUpload, nextRegistration] = await Promise.all([
        api.azuGetUploadSettings(),
        api.azuRegistrationStatus(),
      ]);
      if (!mounted.current) return;
      setUpload(nextUpload);
      setRegistration(nextRegistration);
    } catch (e) {
      if (mounted.current) setError(message(e));
    }
  }, []);

  useEffect(() => {
    mounted.current = true;
    void load();
    const refresh = () => { void load(); };
    window.addEventListener("focus", refresh);
    return () => {
      mounted.current = false;
      window.removeEventListener("focus", refresh);
    };
  }, [load]);

  const run = async (action: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      await action();
    } catch (e) {
      if (mounted.current) setError(message(e));
    } finally {
      if (mounted.current) setBusy(false);
    }
  };

  const saveKey = () => run(async () => {
    const next = await api.azuSaveUploadKey(keyInput);
    setUpload(next);
    setKeyInput("");
    setNotice(t("Upload key saved to Windows Credential Manager."));
  });
  const removeKey = () => run(async () => {
    setUpload(await api.azuRemoveUploadKey());
    setNotice(t("Upload key removed from this computer."));
  });
  const setOptions = (hold: string, copy: AzuCopyKind) => run(async () => {
    setUpload(await api.azuSetUploadOptions(hold, copy));
  });
  const register = () => run(async () => {
    const next = await api.azuRegister();
    setRegistration(next);
    setNotice(next.message);
  });
  const reset = () => run(async () => {
    const next = await api.azuResetRegistration();
    setRegistration(next);
    setNotice(next.message);
  });

  return (
    <section className="kiri-settings-section kiri-settings-section--upload" aria-labelledby="upload-settings-title">
      <div className="kiri-settings-section__heading">
        <div>
          <h2 id="upload-settings-title">{t("Upload to azu-cat")}</h2>
        </div>
      </div>
      <div className="kiri-settings-group">
        <div className="kiri-settings-card kiri-dock-row">
          <div className="kiri-dock-copy">
            <strong>{t("Upload key")}</strong>
            <span>{upload?.configured
              ? `${t("Set")}: ${upload.keyPrefix ?? ""}…`
              : t("Not set. Create an upload key on azu-cat.com under My Files, then paste it here.")}</span>
          </div>
          <div className="kiri-storage-actions">
            {upload?.configured && (
              <button type="button" className="kiri-button kiri-button--secondary" disabled={busy}
                onClick={() => void removeKey()}>{t("Remove Key")}</button>
            )}
          </div>
        </div>
        <div className="kiri-settings-card kiri-dock-row">
          <div className="kiri-dock-copy">
            <strong>{t(upload?.configured ? "Replace upload key" : "Paste upload key")}</strong>
            <input className="azu-key-input" type="password" autoComplete="off" spellCheck={false}
              aria-label={t("Upload key")} placeholder="azk_…" value={keyInput} disabled={busy}
              onChange={(event) => setKeyInput(event.target.value)}
              onKeyDown={(event) => { if (event.key === "Enter" && keyInput.trim()) void saveKey(); }}/>
          </div>
          <div className="kiri-storage-actions">
            <button type="button" className="kiri-button kiri-button--primary" disabled={busy || !keyInput.trim()}
              onClick={() => void saveKey()}>{t("Save Key")}</button>
          </div>
        </div>
        <div className="kiri-settings-card kiri-dock-row">
          <div className="kiri-dock-copy">
            <strong>{t("Keep for")}</strong>
            <span>{t("How long azu-cat keeps each upload.")}</span>
          </div>
          <select className="azu-select" aria-label={t("Keep for")} disabled={busy || !upload}
            value={upload?.hold ?? "keep"}
            onChange={(event) => upload && void setOptions(event.target.value, upload.copy)}>
            {(upload?.holds ?? ["keep"]).map((hold) => (
              <option key={hold} value={hold}>{t(HOLD_LABELS[hold] ?? hold)}</option>
            ))}
          </select>
        </div>
        <div className="kiri-settings-card kiri-dock-row">
          <div className="kiri-dock-copy">
            <strong>{t("Copy after upload")}</strong>
            <span>{t("Press Ctrl+U or the upload button while capturing.")}</span>
          </div>
          <select className="azu-select" aria-label={t("Copy after upload")} disabled={busy || !upload}
            value={upload?.copy ?? "url"}
            onChange={(event) => upload && void setOptions(upload.hold, event.target.value as AzuCopyKind)}>
            {(Object.keys(COPY_LABELS) as AzuCopyKind[]).map((kind) => (
              <option key={kind} value={kind}>{t(COPY_LABELS[kind])}</option>
            ))}
          </select>
        </div>
      </div>

      <div className="kiri-settings-section__heading">
        <div>
          <h2>{t("One-click setup")}<AzuInfoTip text="With Set Up Now, AzuMeowSnap starts with Windows and the Print Screen key opens AzuMeowSnap instead of the Windows snipping tool. Restore Previous Setup puts both back." /></h2>
        </div>
      </div>
      <div className="kiri-settings-group">
        <div className="kiri-settings-card kiri-dock-row">
          <div className="kiri-dock-copy">
            <strong>{t("Start at login and use Print Screen")}</strong>
            <span>{registration
              ? `${t("Start at login")}: ${t(registration.startupEnabled ? "Turned On" : "Turned Off")}　`
                + `Print Screen: ${t(registration.printScreenCaptures ? "AzuMeowSnap" : "Not used")}`
              : "…"}</span>
            <span>{t("Reset puts everything back the way it was before setup.")}</span>
          </div>
          <div className="kiri-storage-actions">
            <button type="button" className="kiri-button kiri-button--primary" disabled={busy || !registration}
              onClick={() => void register()}>{t("Set Up Now")}</button>
            <button type="button" className="kiri-button kiri-button--secondary"
              disabled={busy || !registration} onClick={() => void reset()}>{t("Restore Previous Setup")}</button>
          </div>
        </div>
      </div>
      {notice && <div className="kiri-settings-alert" role="status" style={{ whiteSpace: "pre-line" }}>{notice}</div>}
      {error && <div className="kiri-settings-alert kiri-settings-alert--error" role="alert"
        style={{ whiteSpace: "pre-line" }}>{t(error)}</div>}
    </section>
  );
}
