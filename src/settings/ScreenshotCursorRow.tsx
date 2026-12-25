import { useCallback, useEffect, useId, useRef, useState } from "react";
import { api } from "../lib/ipc";
import { t } from "../i18n";
import { AzuInfoTip } from "./AzuGuide";

/** 截圖含游標：Settings → General. The capture overlay reads the same saved value. */
export function ScreenshotCursorRow() {
  const descriptionId = useId();
  const [on, setOn] = useState<boolean | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const mounted = useRef(false);
  const changing = useRef(false);

  const load = useCallback(async () => {
    if (changing.current) return;
    setError(null);
    try {
      const saved = await api.getScreenshotCursor();
      if (mounted.current && !changing.current) setOn(saved === true);
    } catch {
      if (mounted.current) setError("Couldn't load this setting.");
    }
  }, []);

  useEffect(() => {
    mounted.current = true;
    void load();
    // The overlay's C key can change it while this window stays open.
    const refresh = () => { void load(); };
    window.addEventListener("focus", refresh);
    return () => {
      mounted.current = false;
      window.removeEventListener("focus", refresh);
    };
  }, [load]);

  const change = async () => {
    if (on === null || changing.current) return;
    changing.current = true;
    setBusy(true);
    setError(null);
    try {
      const saved = await api.setScreenshotCursor(!on);
      if (mounted.current) setOn(saved);
    } catch {
      if (mounted.current) setError("Couldn't save this setting.");
    } finally {
      changing.current = false;
      if (mounted.current) setBusy(false);
    }
  };

  return (
    <div className="kiri-settings-card kiri-dock-row" aria-busy={on === null || busy}>
      <div className="kiri-dock-copy">
        <strong>
          {t("Include the mouse cursor in screenshots")}
          <AzuInfoTip text="When this is on, screenshots include the mouse cursor where it was, which helps for tutorials. You can also press C while choosing an area to turn it on or off; Shift+C changes only that one screenshot." />
        </strong>
        <span id={descriptionId}>{t("While choosing an area, press C to turn it on or off.")}</span>
        {error && <span className="kiri-storage-error" role="alert">{t(error)}</span>}
      </div>
      <div className="kiri-storage-actions">
        <button type="button" role="switch" className="kiri-settings-switch"
          aria-label={t("Include the mouse cursor in screenshots")} aria-describedby={descriptionId}
          aria-checked={on === true} disabled={on === null || busy} onClick={() => void change()}>
          <span aria-hidden="true" />
        </button>
      </div>
    </div>
  );
}
