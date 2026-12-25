// AzuMeowSnap: start at login and use the Print Screen key, in one go, and put
// both back. It changes Windows settings, so it lives under General → Advanced
// (new-user test 12/25: on the Upload tab nobody understood what it was for).
// What the two buttons do is unchanged: azu_register / azu_reset_registration.
// Real-machine test 12/25: with it off, Print Screen did nothing in AzuMeowSnap
// and nobody knew why, so until it is on the card says which button to press
// and that the same press also turns on start at login.
// 接手 ShareX（12/25）：a second row gives AzuMeowSnap the four Print Screen
// combinations ShareX uses; Restore Previous Setup puts those back too.
import { useCallback, useEffect, useRef, useState } from "react";
import { api, type AzuRegistrationStatusDto } from "../lib/ipc";
import { t } from "../i18n";
import { AzuInfoTip } from "./AzuGuide";

function message(error: unknown): string {
  return typeof error === "string" ? error : String(error);
}

export function AzuPrintScreenSetup() {
  const [registration, setRegistration] = useState<AzuRegistrationStatusDto | null>(null);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const mounted = useRef(false);
  // A ref, not the busy state: two clicks before the next render must still
  // run the change only once.
  const running = useRef(false);

  const load = useCallback(async () => {
    try {
      const next = await api.azuRegistrationStatus();
      if (mounted.current) setRegistration(next);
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

  const run = async (action: () => Promise<AzuRegistrationStatusDto>) => {
    if (running.current) return;
    running.current = true;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const next = await action();
      if (!mounted.current) return;
      setRegistration(next);
      setNotice(next.message);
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
          <h2>{t("Start at login and use the Print Screen key")}<AzuInfoTip text="Turns on two things at once: AzuMeowSnap starts with Windows, and the Print Screen key opens AzuMeowSnap instead of the Windows snipping tool. Restore Previous Setup puts both back the way they were." /></h2>
        </div>
      </div>
      <div className="kiri-settings-group">
        <div className="kiri-settings-card kiri-dock-row">
          <div className="kiri-dock-copy">
            <strong>{registration
              ? `${t("Start at login")}: ${t(registration.startupEnabled ? "Turned On" : "Turned Off")}　`
                + `Print Screen: ${t(registration.printScreenCaptures ? "AzuMeowSnap" : "Not used")}`
              : "…"}</strong>
            {registration && !registration.printScreenCaptures
              && <span>{t("To make the Print Screen key open AzuMeowSnap, press Turn On Both. That button also makes AzuMeowSnap start with Windows.")}</span>}
            <span>{t("Reset puts everything back the way it was before setup.")}</span>
          </div>
          <div className="kiri-storage-actions">
            <button type="button" className="kiri-button kiri-button--secondary" disabled={busy || !registration}
              onClick={() => void run(api.azuRegister)}>{t("Turn On Both")}</button>
            <button type="button" className="kiri-button kiri-button--secondary"
              disabled={busy || !registration} onClick={() => void run(api.azuResetRegistration)}>{t("Restore Previous Setup")}</button>
          </div>
        </div>
        <div className="kiri-settings-card kiri-dock-row azu-sharex-row">
          <div className="kiri-dock-copy">
            <strong>{t("Take Over ShareX Keys")}{registration ? `　${registration.sharexKeysClaimed} / 4` : ""}</strong>
            <span>{t("Ctrl+Print Screen: done when you let go · Alt+Print Screen: front window · Shift+Print Screen: record MP4 · Ctrl+Shift+Print Screen: record GIF")}</span>
            <span>{t("If ShareX still holds a key, the result says so. Turn that key off in ShareX, then press Take Over Keys again.")}</span>
          </div>
          <div className="kiri-storage-actions">
            <button type="button" className="kiri-button kiri-button--secondary" disabled={busy || !registration}
              onClick={() => void run(api.azuTakeOverSharexKeys)}>{t("Take Over Keys")}</button>
          </div>
        </div>
      </div>
      {notice && <div className="kiri-settings-alert" role="status" style={{ whiteSpace: "pre-line" }}>{notice}</div>}
      {error && <div className="kiri-settings-alert kiri-settings-alert--error" role="alert"
        style={{ whiteSpace: "pre-line" }}>{t(error)}</div>}
    </>
  );
}
