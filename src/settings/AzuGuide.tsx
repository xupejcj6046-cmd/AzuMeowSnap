// AzuMeowSnap: the first-start guide and the ⓘ help mark (series spec 2-1, 2-2).
// "Seen" lives in this WebView's localStorage, never in the settings file, so
// it is not exported: a new computer shows the guide once again, on purpose.
import { type RefObject, useCallback, useEffect, useRef, useState } from "react";
import { t } from "../i18n";
import { useDialogFocusTrap } from "./useDialogFocusTrap";
import "./azu-guide.css";

export const GUIDE_SEEN_KEY = "azuMeowSnap.guideSeen";
const OPEN_EVENT = "azu-open-guide";

export const GUIDE_STEPS = [
  "Press Take a Screenshot at the top of this window, or the screenshot shortcut (shown under Settings → Shortcuts), then drag over the part you want. To make the Print Screen key open AzuMeowSnap, go to Settings → General → Advanced and press Turn On Both. That button also makes AzuMeowSnap start with Windows.",
  "Small buttons appear next to it: draw or type on the picture. Press the check mark to copy it, then press Ctrl+V in a chat to paste it.",
  "Optional: to share a capture as a web link, open Settings → Upload. It shows how to get an upload key from azu-cat and has a button that opens the page. If you only copy and paste, skip this.",
  "Everything you capture stays here in the Library. You can see this guide again in Settings → General.",
] as const;

function seen(): boolean {
  try { return localStorage.getItem(GUIDE_SEEN_KEY) === "1"; } catch { return true; }
}

function markSeen() {
  try { localStorage.setItem(GUIDE_SEEN_KEY, "1"); } catch { /* The guide just shows again next time. */ }
}

/** Opens by itself only when the library is empty the first time it is read:
 *  people who already have captures keep their window as it was. */
export function shouldAutoOpen(libraryEmpty: boolean, alreadySeen: boolean): boolean {
  return libraryEmpty && !alreadySeen;
}

export function openAzuGuide() {
  window.dispatchEvent(new Event(OPEN_EVENT));
}

export function AzuGuide({ libraryEmpty }: { libraryEmpty: boolean | null }) {
  const [step, setStep] = useState<number | null>(null);
  const decided = useRef(false);
  const primary = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    if (decided.current || libraryEmpty === null) return;
    decided.current = true;
    if (shouldAutoOpen(libraryEmpty, seen())) setStep(0);
  }, [libraryEmpty]);

  useEffect(() => {
    const open = () => setStep(0);
    window.addEventListener(OPEN_EVENT, open);
    return () => window.removeEventListener(OPEN_EVENT, open);
  }, []);

  useEffect(() => { if (step !== null) primary.current?.focus(); }, [step]);

  const close = useCallback(() => { markSeen(); setStep(null); }, []);

  if (step === null) return null;
  return <GuideDialog step={step} setStep={setStep} close={close} primary={primary} />;
}

/** Library shortcuts (Ctrl+V paste, Ctrl+F search, Delete…) listen on window:
 *  while the guide is open, keys stop here so nothing happens behind it. */
export function guardGuideKey(event: KeyboardEvent, dialog: HTMLElement | null, close: () => void) {
  if (event.key === "Escape") {
    event.preventDefault();
    close();
  } else if (event.key === "Tab" || (dialog?.contains(event.target as Node) &&
      (event.key === "Enter" || event.key === " ") && !event.ctrlKey && !event.metaKey && !event.altKey)) {
    // Tab goes to the focus trap; Enter / Space press the guide's own button.
    return;
  } else {
    event.preventDefault();
  }
  event.stopPropagation();
}

function GuideDialog({ step, setStep, close, primary }: {
  step: number;
  setStep: (step: number) => void;
  close: () => void;
  primary: RefObject<HTMLButtonElement | null>;
}) {
  const dialogRef = useDialogFocusTrap<HTMLDivElement>();
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => guardGuideKey(event, dialogRef.current, close);
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [close, dialogRef]);
  const last = step === GUIDE_STEPS.length - 1;
  return (
    <div className="azu-guide" role="dialog" aria-modal="true" aria-labelledby="azu-guide-title"
      ref={dialogRef} tabIndex={-1}>
      <div className="azu-guide__card">
        <h2 id="azu-guide-title">{t("Getting started")}<span className="azu-guide__count">{step + 1} / {GUIDE_STEPS.length}</span></h2>
        <p>{t(GUIDE_STEPS[step])}</p>
        <div className="azu-guide__actions">
          <button type="button" className="kiri-button kiri-button--secondary" onClick={close}>{t("Skip")}</button>
          <button type="button" ref={primary} className="kiri-button kiri-button--primary"
            onClick={() => (last ? close() : setStep(step + 1))}>{t(last ? "Start using it" : "Next")}</button>
        </div>
      </div>
    </div>
  );
}

/** Settings → General: open the guide again. */
export function AzuGuideSettingRow() {
  return (
    <div className="kiri-settings-group">
      <div className="kiri-settings-card kiri-dock-row">
        <div className="kiri-dock-copy">
          <strong>{t("Getting started guide")}</strong>
          <span>{t("Shows the four steps from the first start again.")}</span>
        </div>
        <button type="button" className="kiri-button kiri-button--secondary" onClick={openAzuGuide}>
          {t("Show again")}
        </button>
      </div>
    </div>
  );
}

/** Circled "i" next to an option: hover or keyboard focus shows one or two plain sentences at once. */
export function AzuInfoTip({ text }: { text: string }) {
  const label = t(text);
  return (
    <span className="azu-info" tabIndex={0} role="note" aria-label={label}>
      <span aria-hidden="true">i</span>
      <span className="azu-info__bubble" aria-hidden="true">{label}</span>
    </span>
  );
}
