import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { api, type ScrollCaptureStatusDto } from "../lib/ipc";
import { fmt, t } from "../i18n";
import { KiriIcon } from "../components/KiriIcons";
import { isTextComposition } from "../annotation/text-composition.js";
import { useScrollCaptureDrag } from "./useScrollCaptureDrag";
import "./scroll-capture.css";

const STATUS_INTERVAL_MS = 180;
// 12/26：沒捲到時照實講，一頁放得下的畫面改給「這頁不用捲，存成一般截圖」。
const NOT_SCROLLED = "No scrolling detected yet. To capture more, put the mouse in the frame and scroll down slowly. If everything already fits, save it as a normal screenshot.";
const AUTO_NO_MOTION = "Auto scroll could not move this page. If everything already fits, save it as a normal screenshot. If only part of the window scrolls, put the mouse there and scroll by hand.";
const SINGLE_FRAME = "No scrolling needed: save as a normal screenshot";
// 接不上、又還沒拼到東西時，存框裡現在的畫面（12/26 第二次審查）。
const SINGLE_NOW = "Save as a normal screenshot";
const RECONNECT = "Return to captured content to continue.";
const SINGLE_UNAVAILABLE = "The current image in the frame is not available. Try again, or cancel.";
// 到長度上限不默默存成截斷的圖；%d 是目前拼好的高度。
const LIMIT_REACHED = "Reached the length limit (%d px). The part below was not captured. Save the captured area or cancel.";
type DetailPreview = NonNullable<ScrollCaptureStatusDto["detailPreview"]>;
type PreviewBuffer = {
  detail: DetailPreview;
  token: number;
  phase: "loading" | "decoding" | "ready" | "failed";
};
type PreviewPresentation = {
  sessionId: string;
  slots: [PreviewBuffer | null, PreviewBuffer | null];
  active: 0 | 1 | null;
};

function samePreview(left: DetailPreview | undefined, right: DetailPreview): boolean {
  return !!left && left.image === right.image && left.top === right.top && left.left === right.left &&
    left.width === right.width && left.height === right.height && left.displayScale === right.displayScale;
}

function phaseMessage(phase: ScrollCaptureStatusDto["phase"] | undefined, auto = false): string {
  switch (phase) {
    case "capturing": return auto ? "Scrolling down automatically…" : "Scroll up or down";
    case "reconnecting": return RECONNECT;
    case "finishing": return "Finishing capture…";
    case "saving": return "Saving…";
    case "failed": return "Could not finish scrolling capture. Try again.";
    case "limit": return LIMIT_REACHED;
    default: return "Preparing scrolling capture…";
  }
}

function actionError(error: unknown, fallback: string): string {
  const message = String(error);
  for (const known of [
    RECONNECT,
    LIMIT_REACHED,
    SINGLE_UNAVAILABLE,
    "Could not save scrolling capture. Try again.",
    "Stop scrolling briefly, then choose Done.",
    "No scrolling content has been captured yet.",
    "Save the captured area first, then pin it from the completion preview.",
    "Scrolling capture is already finishing.",
    NOT_SCROLLED,
  ]) if (message.includes(known)) return known;
  return fallback;
}

export function ScrollCaptureWindow({ sessionId, compact = false }: { sessionId: string; compact?: boolean }) {
  const drag = useScrollCaptureDrag(sessionId);
  const [status, setStatus] = useState<ScrollCaptureStatusDto | null>(null);
  const [pollFailed, setPollFailed] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [action, setAction] = useState<"finish" | "pin" | "cancel" | null>(null);
  const [autoPending, setAutoPending] = useState(false);
  const [previewFollowRevision, refreshPreview] = useState(0);
  const actionRef = useRef<"finish" | "pin" | "cancel" | null>(null);
  const actionGeneration = useRef(0);
  const settled = useRef(false);
  const stopPolling = useRef<() => void>(() => {});
  const recoveryError = useRef<object | null>(null);
  const statusRef = useRef(status);
  statusRef.current = status;
  const mounted = useRef(false);
  const preview = useRef<HTMLDivElement>(null);
  const inspectingPreview = useRef(false);
  const [presentation, setPresentation] = useState<PreviewPresentation>(() => ({
    sessionId, slots: [null, null], active: null,
  }));
  const presentationRef = useRef(presentation);
  const previewToken = useRef(0);
  const previousPreview = useRef<{ detail: DetailPreview; scale: number } | null>(null);
  const sourceFollow = useRef<{ top: number; direction: number } | null>(null);
  const commitPresentation = useCallback((next: PreviewPresentation) => {
    presentationRef.current = next;
    setPresentation(next);
  }, []);
  const detail = presentation.sessionId === sessionId && presentation.active !== null
    ? presentation.slots[presentation.active]?.detail : null;
  const displayScale = detail && detail.displayScale > 0 ? detail.displayScale : 1;
  const sourceViewportTop = (status?.contentOrigin ?? 0) + (status?.viewportTop ?? 0);

  useEffect(() => {
    mounted.current = true;
    let disposed = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let failures = 0;
    stopPolling.current = () => {
      if (timer !== undefined) clearTimeout(timer);
      timer = undefined;
    };
    const poll = async () => {
      if (disposed || settled.current) return;
      const recoveryAtRequest = recoveryError.current;
      try {
        const next = await api.scrollCaptureStatus(sessionId);
        if (disposed || settled.current || next.sessionId !== sessionId) return;
        if (recoveryAtRequest && recoveryError.current === recoveryAtRequest && next.phase === "capturing") {
          recoveryError.current = null;
          setError(null);
        }
        failures = 0;
        setPollFailed(false);
        // New content was stitched since Done said nothing was: that is old news.
        if ((next.segments ?? 0) > 0) setError(previous => previous === NOT_SCROLLED ? null : previous);
        // Keep an encoded image and its coordinates together while a newer
        // accepted source position is still waiting for its PNG.
        setStatus(previous => ({
          ...next, detailPreview: next.detailPreview ?? previous?.detailPreview ?? null,
        }));
      } catch {
        if (disposed || settled.current) return;
        failures++;
        if (failures >= 3) setPollFailed(true);
      } finally {
        // A slow capture or image encode never creates overlapping requests.
        if (!disposed && !settled.current) timer = setTimeout(() => void poll(), STATUS_INTERVAL_MS);
      }
    };
    if (sessionId) void poll();
    else setPollFailed(true);
    return () => {
      disposed = true;
      mounted.current = false;
      stopPolling.current();
    };
  }, [sessionId]);

  useLayoutEffect(() => {
    if (presentationRef.current.sessionId === sessionId) return;
    commitPresentation({ sessionId, slots: [null, null], active: null });
    previousPreview.current = null;
    sourceFollow.current = null;
    inspectingPreview.current = false;
  }, [sessionId, commitPresentation]);

  useLayoutEffect(() => {
    const incoming = status?.sessionId === sessionId ? status.detailPreview : null;
    if (compact || !incoming || incoming.width <= 0 || incoming.height <= 0) return;
    // Record source motion even while a PNG is pending or the user is looking
    // at an older frame. Neither clock may consume a later frame's direction.
    const follow = sourceFollow.current;
    if (!follow) sourceFollow.current = { top: sourceViewportTop, direction: 0 };
    else if (follow.top !== sourceViewportTop) {
      sourceFollow.current = { top: sourceViewportTop, direction: Math.sign(sourceViewportTop - follow.top) };
    }
    const current = presentationRef.current;
    const front = current.active === null ? null : current.slots[current.active];
    const back = current.active === 0 ? 1 : 0;
    const pending = current.slots[back];
    if (samePreview(front?.detail, incoming)) {
      // A rapid reversal can return to the displayed image before the next
      // image decodes. Invalidate that obsolete decode without touching front.
      if (pending) {
        const slots: PreviewPresentation["slots"] = [...current.slots];
        slots[back] = null;
        commitPresentation({ ...current, slots });
      }
      return;
    }
    if (samePreview(pending?.detail, incoming)) {
      if (pending?.phase === "ready" && (!inspectingPreview.current || current.active === null)) {
        commitPresentation({ ...current, active: back });
      }
      return;
    }
    const slots: PreviewPresentation["slots"] = [...current.slots];
    slots[back] = { detail: incoming, token: ++previewToken.current, phase: "loading" };
    commitPresentation({ ...current, slots });
  }, [status?.detailPreview, sourceViewportTop, sessionId, compact, previewFollowRevision, commitPresentation]);

  const loadPreview = async (slot: 0 | 1, token: number, element: HTMLImageElement) => {
    const current = presentationRef.current;
    const buffer = current.slots[slot];
    if (!mounted.current || current.sessionId !== sessionId || buffer?.token !== token || buffer.phase !== "loading") return;
    const slots: PreviewPresentation["slots"] = [...current.slots];
    slots[slot] = { ...buffer, phase: "decoding" };
    commitPresentation({ ...current, slots });
    let ready = false;
    try {
      if (typeof element.decode === "function") await element.decode();
      ready = element.complete && element.naturalWidth > 0 && element.getAttribute("src") === buffer.detail.image;
    } catch { /* The old decoded frame remains visible on load/decode failure. */ }
    const latest = presentationRef.current;
    if (!mounted.current || latest.sessionId !== sessionId || latest.slots[slot]?.token !== token ||
      latest.slots[slot]?.phase !== "decoding") return;
    const next: PreviewPresentation["slots"] = [...latest.slots];
    next[slot] = { ...buffer, phase: ready ? "ready" : "failed" };
    commitPresentation({ ...latest, slots: next,
      active: ready && (!inspectingPreview.current || latest.active === null) ? slot : latest.active });
  };

  const failPreview = (slot: 0 | 1, token: number) => {
    const current = presentationRef.current;
    const buffer = current.slots[slot];
    if (!mounted.current || current.sessionId !== sessionId || buffer?.token !== token) return;
    const slots: PreviewPresentation["slots"] = [...current.slots];
    slots[slot] = { ...buffer, phase: "failed" };
    commitPresentation({ ...current, slots });
  };

  useLayoutEffect(() => {
    const element = preview.current;
    if (!element || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => refreshPreview(value => value + 1));
    observer.observe(element);
    return () => observer.disconnect();
  }, [compact]);

  useLayoutEffect(() => {
    const element = preview.current;
    if (!element || !detail || detail.width <= 0 || detail.height <= 0) return;
    const scale = Math.min(element.clientWidth / detail.width, 1 / displayScale);
    if (scale <= 0) return;
    const previous = previousPreview.current;
    const maxTop = Math.max(0, detail.height * scale - element.clientHeight);
    if (previous && (previous.detail.top !== detail.top || previous.scale !== scale)) {
      element.scrollTop = Math.max(0, Math.min(maxTop,
        element.scrollTop * scale / previous.scale + (previous.detail.top - detail.top) * scale));
    }
    element.scrollLeft = 0;
    previousPreview.current = { detail, scale };
    if (inspectingPreview.current) return;
    const direction = sourceFollow.current?.direction ?? 0;
    const viewportBottom = sourceViewportTop + (status?.viewportHeight ?? 0);
    // Do not move the old pixels toward an image that is still loading. When
    // only status has arrived, follow within the available crop, but hold its
    // position if the newly reached edge is outside it.
    if (status?.detailPreview && !samePreview(detail, status.detailPreview)) return;
    if (previous?.detail === detail &&
      ((direction > 0 && viewportBottom > detail.top + detail.height) ||
       (direction < 0 && sourceViewportTop < detail.top))) return;
    const top = Math.max(0, sourceViewportTop - detail.top) * scale;
    const bottom = Math.min(detail.height, viewportBottom - detail.top) * scale;
    if (bottom > top) {
      const target = direction > 0 ? bottom - element.clientHeight : direction < 0 ? top :
        (top + bottom - element.clientHeight) / 2;
      element.scrollTop = Math.max(0, Math.min(maxTop, target));
    }
  }, [detail, displayScale, sourceViewportTop, status?.viewportHeight, status?.detailPreview, compact, previewFollowRevision]);

  const inspectPreview = () => { inspectingPreview.current = true; };
  const resumePreview = () => {
    inspectingPreview.current = false;
    refreshPreview(value => value + 1);
  };

  const finish = useCallback(async (allowPartial = false, pinOnTop = false, singleFrame = false) => {
    if (actionRef.current || settled.current || !sessionId) return;
    // Pin is a complete-result action. Partial saving stays an explicit,
    // separately labelled choice, followed by the completion card's Pin.
    if (pinOnTop && (allowPartial || statusRef.current?.canSavePartial)) return;
    const generation = ++actionGeneration.current;
    const nextAction = pinOnTop ? "pin" : "finish";
    actionRef.current = nextAction;
    recoveryError.current = null;
    setAction(nextAction);
    setError(null);
    try {
      await api.finishScrollCapture(sessionId, allowPartial, pinOnTop, singleFrame);
      // Keep the successful operation locked until the native panel closes.
      // Polls and repeated clicks must not target a session being torn down.
      settled.current = true;
      stopPolling.current();
      actionRef.current = nextAction;
      if (mounted.current) setAction(nextAction);
    } catch (failure) {
      if (!mounted.current || settled.current || generation !== actionGeneration.current) return;
      const message = actionError(failure, "Could not finish scrolling capture. Try again.");
      recoveryError.current = message === RECONNECT ? {} : null;
      setError(message);
      actionRef.current = null;
      setAction(null);
    }
  }, [sessionId]);

  const cancel = useCallback(async () => {
    if (settled.current || actionRef.current === "cancel" || statusRef.current?.phase === "saving" || !sessionId) return;
    // Finishing may still be waiting for a settled final frame. Cancellation
    // owns a new generation so its older finish rejection cannot overwrite it.
    const generation = ++actionGeneration.current;
    actionRef.current = "cancel";
    recoveryError.current = null;
    setAction("cancel");
    setError(null);
    try {
      await api.cancelScrollCapture(sessionId);
      settled.current = true;
      stopPolling.current();
    } catch {
      if (!mounted.current || settled.current || generation !== actionGeneration.current) return;
      setError("Could not cancel scrolling capture. Try again.");
      actionRef.current = null;
      setAction(null);
    }
  }, [sessionId]);

  // 自動捲動開關：切換後馬上顯示，下一次讀狀態再以喵截那邊為準。
  const toggleAuto = useCallback(async (on: boolean) => {
    if (!sessionId || settled.current) return;
    setAutoPending(true);
    setStatus(previous => previous && { ...previous, autoScroll: on, notice: null });
    try {
      const applied = await api.setScrollCaptureAuto(sessionId, on);
      if (mounted.current) setStatus(previous => previous && { ...previous, autoScroll: applied });
    } catch {
      // The next status read restores the real state.
    } finally {
      if (mounted.current) setAutoPending(false);
    }
  }, [sessionId]);

  const busy = action !== null || status?.phase === "finishing" || status?.phase === "saving";
  const canCancel = !settled.current && action !== "cancel" && status?.phase !== "saving";
  const partial = !!status?.canSavePartial &&
    (status.phase === "reconnecting" || status.phase === "failed" || status.phase === "limit");
  const canFinish = !busy && !!status && status.width > 0 && status.height > 0 &&
    (status.phase === "capturing" || status.phase === "limit" || status.phase === "failed" || partial);
  const canPin = canFinish && !partial;
  const autoOn = !!status?.autoSupported && !!status.autoScroll;
  const limited = status?.phase === "limit";
  // 12/26 second review: why the capture stopped, and the length limit, are
  // never hidden behind an older hint, notice or error.
  const failure = status?.phase === "failed" ? status.message || null : null;
  const staleHint = !error || error === RECONNECT || error === NOT_SCROLLED || error === LIMIT_REACHED;
  const notice = error || pollFailed || status?.message || limited ? null : status?.notice || null;
  const message = failure ?? (limited && staleHint ? LIMIT_REACHED : null) ?? error ??
    (pollFailed ? "Could not update scrolling capture. Try again." :
      status?.message || notice || phaseMessage(status?.phase, autoOn));
  const shown = message === LIMIT_REACHED ? fmt(message, status?.height ?? 0) : t(message);
  // Nothing stitched yet: offer the frame as it is now, said plainly. With
  // nothing to scroll that is the whole page; when nothing connects, the
  // current view beats the first one (12/26 second review).
  // Only a capture that reports nothing stitched: replacing "Save captured
  // area" needs to know there is nothing more to lose.
  const nothingStitched = !!status && status.frames > 0 && status.segments === 0;
  const single = nothingStitched && (status.phase === "reconnecting" ||
    (status.phase === "capturing" && !partial &&
      (error === NOT_SCROLLED || status.notice === NOT_SCROLLED || status.notice === AUTO_NO_MOTION)));
  const singleLabel = status?.phase === "reconnecting" ? SINGLE_NOW : SINGLE_FRAME;
  const finishKey = status?.finishKey || null;
  // 第一次用也看得懂：手動時列出三個步驟，自動時說它會自己停、怎麼中途停下。
  const guiding = !!status && (status.phase === "starting" || status.phase === "capturing" ||
    status.phase === "reconnecting");
  const segments = Math.max(0, Math.trunc(status?.segments ?? 0));

  return (
    <section className={`kiri-dark kiri-scroll-capture${compact ? " kiri-scroll-capture--compact" : ""}`}
      aria-label={t("Scrolling Screenshot")}
      onKeyDown={event => {
        if (isTextComposition(event.nativeEvent) || event.repeat) return;
        if (event.key === "Escape") {
          event.preventDefault(); event.stopPropagation();
          if (canCancel) void cancel();
        }
        // Only an explicit action inside this panel owns Return. The source
        // application's keyboard and scrolling remain entirely native.
      }}>
      {!compact && <header className="kiri-scroll-capture__header" {...drag}>
        <KiriIcon name="arrows.up.down" size={15} />
        <span>{t("Scrolling Screenshot")}</span>
        {status && status.width > 0 && <output className="kiri-scroll-capture__dimensions"
          aria-label={t("Captured image size")}>{status.width} × {status.height}</output>}
      </header>}
      {!compact && <div ref={preview} className="kiri-scroll-capture__preview"
        aria-label={t("Captured area preview")} tabIndex={0}
        onPointerEnter={inspectPreview}
        onWheel={inspectPreview}
        onPointerDown={inspectPreview}
        onPointerLeave={resumePreview}
        onBlur={resumePreview}
        onKeyDown={event => {
          if (["ArrowUp", "ArrowDown", "PageUp", "PageDown", "Home", "End", " "].includes(event.key)) {
            inspectPreview();
          }
        }}>
        <div className="kiri-scroll-capture__image" data-empty={!detail || undefined} style={detail ? {
              maxWidth: detail.width / displayScale, aspectRatio: `${detail.width} / ${detail.height}`,
            } : undefined}>
          {([0, 1] as const).map(slot => {
            const buffer = presentation.sessionId === sessionId ? presentation.slots[slot] : null;
            const visible = !!detail && presentation.active === slot;
            return <img key={slot} src={buffer?.detail.image} decoding="async"
              data-preview-slot={slot} data-visible={visible || undefined} aria-hidden={!visible}
              onLoad={event => { if (buffer) void loadPreview(slot, buffer.token, event.currentTarget); }}
              onError={() => { if (buffer) failPreview(slot, buffer.token); }}
              alt={visible ? t("Captured area preview") : ""} draggable={false} />;
          })}
        </div>
        {!detail && <div className="kiri-scroll-capture__placeholder">
            <KiriIcon name="arrows.up.down" size={22} />
            <span>{t("Preparing preview…")}</span>
          </div>}
      </div>}
      {!compact && status?.autoSupported && <label className="kiri-scroll-capture__auto">
        <input type="checkbox" role="switch" checked={autoOn}
          disabled={busy || autoPending || settled.current || limited}
          aria-checked={autoOn}
          onChange={event => void toggleAuto(event.currentTarget.checked)} />
        <span>{t("Auto scroll")}</span>
        <span className="kiri-scroll-capture__trial">{t("Trial")}</span>
      </label>}
      {!compact && guiding && <div className="kiri-scroll-capture__guide">
        {autoOn ? <p className="kiri-scroll-capture__auto-hint">
            {t("It stops by itself at the end of the page.")}{" "}
            {finishKey ? fmt("To stop here, choose Done or press %@ again. Moving the mouse switches to scrolling by hand.", finishKey)
              : t("To stop here, choose Done. Moving the mouse switches to scrolling by hand.")}
          </p> :
          <ol className="kiri-scroll-capture__steps">
            <li>{t("Move the mouse into the frame")}</li>
            <li>{t("Scroll down slowly with the mouse wheel")}</li>
            <li>{finishKey ? fmt("When you reach the end, choose Done or press %@ again", finishKey)
              : t("When you reach the end, choose Done")}</li>
          </ol>}
      </div>}
      {!compact && guiding && status?.escapeUnavailable && <p className="kiri-scroll-capture__esc-note">
        {t("Another app is using Esc. To stop, choose Cancel here.")}</p>}
      {!compact && status && status.width > 0 && <output className="kiri-scroll-capture__progress"
        aria-live="polite">{fmt("Stitched %d parts · %d px tall", segments, status.height)}</output>}
      <div className="kiri-scroll-capture__status" role="status" aria-live="polite"
        {...(compact ? drag : {})}
        data-error={!!error || pollFailed || status?.phase === "failed" || undefined}
        data-notice={!!notice || undefined}
        title={shown}>{shown}</div>
      <footer className="kiri-scroll-capture__actions">
        <button type="button" className="kiri-scroll-capture__cancel"
          disabled={!canCancel} onClick={() => void cancel()}
          aria-label={t("Cancel")} title={status?.escapeUnavailable ? t("Cancel") : t("Cancel (Esc)")}>
          <KiriIcon name="xmark" size={15} />
          <span>{t("Cancel")}</span>
        </button>
        <button type="button" className="kiri-scroll-capture__pin"
          disabled={!canPin} onClick={() => void finish(false, true, single)}
          aria-label={t("Pin Screenshot on Top")} aria-busy={action === "pin" || undefined}
          title={partial ? t("Save the captured area first, then pin it from the completion preview.") :
            t("Pin Screenshot on Top")}>
          <KiriIcon name="pin" size={15} />
          <span>{t("Pin")}</span>
        </button>
        <button type="button" className="kiri-primary-button kiri-scroll-capture__done"
          disabled={!canFinish} onClick={() => void (single ? finish(false, false, true) : finish(partial))}
          data-single={single || undefined}
          title={single ? t(singleLabel) : partial ? t("Only the connected captured area will be saved.") :
            t("Done — Copy to clipboard")}>
          <KiriIcon name="checkmark" size={15} />
          <span>{busy && action !== "pin" ? t(action === "cancel" ? "Cancelling…" : "Saving…") :
            t(single ? singleLabel : partial ? "Save captured area" : "Done")}</span>
        </button>
      </footer>
    </section>
  );
}
