//! Session ownership for continuous, user-driven scrolling screenshots.
//! Raw frames, stitching and PNG previews run independently of the UI thread.
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use image::{ImageFormat, RgbaImage};
use serde::Serialize;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Shortcut, ShortcutState};

use crate::capture::scroll::{self, ScrollSource};
use crate::capture::scroll_frames::ScrollFrame;
use crate::commands::RectDto;
use crate::core::auto_scroll::{self, AutoScroll};
use crate::core::geometry::Rect;
use crate::core::scroll_document::{ScrollDocument, ScrollUpdate};
use crate::platform::{self, TransientWindowRole};
use crate::state::{AppState, CaptureSession, CompletionPreviewDto};

const PANEL: &str = "scroll-capture";
const REGION: &str = "scroll-capture-region";
const RECONNECT: &str = "Return to captured content to continue.";
const SAVE_FAILED: &str = "Could not save scrolling capture. Try again.";
const INACTIVE: &str = "This scrolling capture is no longer active.";
const SOURCE_FAILED: &str = "Scrolling capture stopped. Save the captured area or cancel.";
const PIN_PARTIAL: &str = "Save the captured area first, then pin it from the completion preview.";
// 12/25：沒捲到就按完成，不再默默存一張只有框選那一格的圖。
const NOT_SCROLLED: &str =
    "No scrolling detected yet. Move the mouse into the frame and scroll down slowly.";
const AUTO_MOUSE_MOVED: &str =
    "Auto scroll stopped because the mouse moved. Scroll by hand, or turn Auto scroll back on.";
const AUTO_NO_MOTION: &str =
    "This window did not scroll by itself. Put the mouse over the part that scrolls and scroll by hand.";
const AUTO_LOST: &str =
    "Auto scroll lost its place. Scroll back up a little, then scroll down slowly by hand.";
const FINISHING: &str = "Scrolling capture is already finishing.";
const KEEP_STILL: &str = "Stop scrolling briefly, then choose Done.";
const NOTHING_CAPTURED: &str = "No scrolling content has been captured yet.";

/// Done pressed with Enter has no panel request to report to: show the
/// reason in the panel instead. Only fixed, translated sentences are shown.
fn notice_for(message: &str) -> Option<&'static str> {
    [
        NOT_SCROLLED, RECONNECT, SAVE_FAILED, SOURCE_FAILED, FINISHING, KEEP_STILL,
        NOTHING_CAPTURED,
    ]
    .into_iter()
    .find(|known| message.contains(known))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StartupStage {
    Cancelled,
    SourceSelection,
    OverlayTransition,
    RegionWindow,
    RegionPlacement,
    RegionPointerPassthrough,
    #[cfg_attr(not(windows), allow(dead_code))]
    RegionExclusion,
    PanelWindow,
    PanelPlacement,
    #[cfg_attr(not(windows), allow(dead_code))]
    PanelExclusion,
    WindowDispatch,
    CaptureStream,
}

impl StartupStage {
    fn label(self) -> &'static str {
        match self {
            Self::Cancelled => "cancelled",
            Self::SourceSelection => "select-source",
            Self::OverlayTransition => "close-overlay",
            Self::RegionWindow => "create-region-window",
            Self::RegionPlacement => "place-region-window",
            Self::RegionPointerPassthrough => "region-pointer-passthrough",
            Self::RegionExclusion => "exclude-region-window",
            Self::PanelWindow => "create-panel-window",
            Self::PanelPlacement => "place-panel-window",
            Self::PanelExclusion => "exclude-panel-window",
            Self::WindowDispatch => "dispatch-control-windows",
            Self::CaptureStream => "start-capture-stream",
        }
    }
}

struct StartupFailure {
    stage: StartupStage,
    detail: String,
}

impl StartupFailure {
    fn new(stage: StartupStage, error: impl Into<anyhow::Error>) -> Self {
        // Convert ordinary native errors too: alternate Display alone does not
        // walk a tauri/thiserror source chain unless it is wrapped by anyhow.
        Self::detail(stage, format!("{:#}", error.into()))
    }

    fn detail(stage: StartupStage, detail: impl Into<String>) -> Self {
        Self {
            stage,
            detail: detail.into(),
        }
    }

    fn cancelled() -> Self {
        Self::detail(StartupStage::Cancelled, INACTIVE)
    }

    fn message(&self) -> &'static str {
        match self.stage {
            StartupStage::Cancelled => INACTIVE,
            StartupStage::SourceSelection
                if self
                    .detail
                    .contains("Select a scrolling area fully inside one application window.") =>
            {
                "Select a scrolling area fully inside one application window."
            }
            StartupStage::RegionExclusion | StartupStage::PanelExclusion => {
                if self
                    .detail
                    .contains("Scrolling capture requires Windows 10 version 2004 or later.")
                {
                    "Scrolling capture requires Windows 10 version 2004 or later."
                } else if self.detail.contains(
                    "Scrolling capture requires desktop composition to exclude its controls.",
                ) {
                    "Scrolling capture requires desktop composition to exclude its controls."
                } else {
                    "Could not exclude Kiri controls from scrolling capture."
                }
            }
            StartupStage::OverlayTransition
            | StartupStage::RegionWindow
            | StartupStage::RegionPlacement
            | StartupStage::RegionPointerPassthrough
            | StartupStage::PanelWindow
            | StartupStage::PanelPlacement
            | StartupStage::WindowDispatch => "Could not create scrolling capture controls.",
            StartupStage::CaptureStream => "Could not start the scrolling capture stream.",
            StartupStage::SourceSelection => "Could not start scrolling capture.",
        }
    }

    fn notice(&self, cancelled: bool) -> Option<&'static str> {
        (!cancelled && self.stage != StartupStage::Cancelled).then(|| self.message())
    }

    fn diagnostic(&self) -> String {
        format!(
            "{} [stage={}]: {}",
            self.message(),
            self.stage.label(),
            self.detail
        )
    }
}

#[derive(Default)]
pub(crate) struct ScrollCaptureState(Mutex<Option<Arc<Session>>>);
impl ScrollCaptureState {
    pub(crate) fn is_active(&self) -> bool {
        self.0.lock().unwrap().is_some()
    }
    fn cancel_owned(&self, id: uuid::Uuid) {
        let Ok(session) = self.get(id) else { return };
        // Destruction during normal teardown must not turn a startup failure
        // into a user cancellation or affect a later session with the same label.
        if !session.closing.load(Ordering::Acquire) {
            let _ = session.requests.lock().unwrap().cancel();
        }
    }
    fn release_closed(&self, id: uuid::Uuid, windows_gone: bool) -> bool {
        if !windows_gone {
            return false;
        }
        let mut active = self.0.lock().unwrap();
        if active.as_ref().is_some_and(|session| {
            session.id == id && session.cleanup_complete.load(Ordering::Acquire)
        }) {
            active.take();
            return true;
        }
        false
    }
    fn get(&self, id: uuid::Uuid) -> Result<Arc<Session>, String> {
        self.0
            .lock()
            .unwrap()
            .as_ref()
            .filter(|s| s.id == id)
            .cloned()
            .ok_or_else(|| INACTIVE.to_string())
    }
}

struct Session {
    id: uuid::Uuid,
    requests: Mutex<Requests>,
    status: Mutex<ScrollStatus>,
    panel_geometry: PanelGeometry,
    window_labels: Vec<String>,
    // No startup or shortcut path may show a window before its capture policy
    // is ready. A Windows region guide can remain hidden for the whole session.
    region_showable: AtomicBool,
    panel_showable: AtomicBool,
    closing: AtomicBool,
    cleanup_complete: AtomicBool,
    /// 自動捲動：這個平台做得到才會是 true。
    auto_supported: bool,
    /// 目前這一次要不要自動捲；使用者動滑鼠會先關掉，不改存下來的偏好。
    auto: AtomicBool,
    /// 每次切換加一，讓捲動的那條線從頭開始（重新放游標、重新計算步數）。
    auto_generation: AtomicU64,
}

impl Session {
    fn set_auto(&self, on: bool) {
        let on = on && self.auto_supported;
        self.auto.store(on, Ordering::Release);
        self.auto_generation.fetch_add(1, Ordering::AcqRel);
        let mut status = self.status.lock().unwrap();
        status.auto_scroll = on;
        status.notice = None;
    }

    /// 自動捲動停下來，交給使用者自己捲，並在面板上說原因。
    fn pause_auto(&self, notice: &'static str) {
        self.auto.store(false, Ordering::Release);
        self.auto_generation.fetch_add(1, Ordering::AcqRel);
        let mut status = self.status.lock().unwrap();
        status.auto_scroll = false;
        status.notice = Some(notice);
    }

    #[cfg(any(windows, test))]
    fn prepare_windows_region_guide(
        &self,
        exclude: impl FnOnce() -> anyhow::Result<()>,
        hide: impl FnOnce() -> anyhow::Result<()>,
    ) -> Result<(), StartupFailure> {
        self.region_showable.store(false, Ordering::Release);
        match exclude() {
            Ok(()) => self.region_showable.store(true, Ordering::Release),
            Err(error) => {
                let failure = StartupFailure::new(StartupStage::RegionExclusion, error);
                // Keep the watched window alive until normal teardown. Closing
                // it here would cancel the session through its Destroyed event.
                hide().map_err(|error| {
                    StartupFailure::detail(
                        StartupStage::RegionExclusion,
                        format!(
                            "{}; could not keep region guide hidden: {error:#}",
                            failure.detail
                        ),
                    )
                })?;
                log::warn!(
                    "[scroll] region guide hidden fallback: {}",
                    failure.diagnostic()
                );
            }
        }
        Ok(())
    }

    fn show_windows(&self, mut show: impl FnMut(&str, TransientWindowRole)) {
        if self.closing.load(Ordering::Acquire) {
            return;
        }
        if self.region_showable.load(Ordering::Acquire) {
            show(REGION, TransientWindowRole::ScrollCaptureRegion);
        }
        if self.panel_showable.load(Ordering::Acquire) {
            show(PANEL, TransientWindowRole::RecordingControls);
        }
    }
}

/// Fixed geometry of the source display, in global logical coordinates.
/// Panel movement must not depend on the mutable capture-state lock.
#[derive(Clone, Copy)]
struct PanelGeometry {
    screen: Rect,
    selection: Rect,
    width: f64,
    height: f64,
    backing_scale: f64,
}

#[derive(Default)]
struct Requests {
    cancelled: bool,
    saving: bool,
    // Remains owned while a request is local to the worker during native
    // stop/drain, before the final persistence gate is entered.
    finishing: bool,
    finish: Option<FinishRequest>,
}
struct FinishRequest {
    since: Instant,
    allow_partial: bool,
    destination: CompletionDestination,
    reply: mpsc::Sender<Result<(), String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CompletionDestination {
    Preview,
    Pin,
}

struct CompletedCapture {
    preview: CompletionPreviewDto,
    destination: CompletionDestination,
}
impl Requests {
    fn cancel(&mut self) -> Result<(), String> {
        if self.saving {
            return Err("Scrolling capture is already saving.".into());
        }
        self.cancelled = true;
        self.finishing = false;
        if let Some(request) = self.finish.take() {
            let _ = request.reply.send(Err(INACTIVE.into()));
        }
        Ok(())
    }
    fn finish(&mut self, request: FinishRequest) -> Result<(), String> {
        if self.cancelled {
            return Err(INACTIVE.into());
        }
        if self.saving || self.finishing {
            return Err(FINISHING.into());
        }
        if request.allow_partial && request.destination == CompletionDestination::Pin {
            return Err(PIN_PARTIAL.into());
        }
        self.finishing = true;
        self.finish = Some(request);
        Ok(())
    }

    fn finish_failed(&mut self) {
        self.finishing = false;
        self.saving = false;
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScrollStatus {
    session_id: uuid::Uuid,
    phase: &'static str,
    width: u32,
    height: u32,
    revision: u64,
    frames: u64,
    detail_preview: Option<DetailPreview>,
    viewport_top: u32,
    viewport_height: u32,
    content_origin: i64,
    can_save_partial: bool,
    message: Option<&'static str>,
    /// 真的接上去的段數（往上或往下長出新內容的次數）。
    segments: u32,
    auto_scroll: bool,
    auto_supported: bool,
    /// 要使用者知道的事（自動捲動停了、還沒捲到等），接上新內容就清掉。
    notice: Option<&'static str>,
    /// Esc 被別的程式佔走了：面板要說改按「取消」。
    escape_unavailable: bool,
}
/// One atomic native-pixel preview: its image and document coordinates must
/// always move together, even when encoding lags behind the latest viewport.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DetailPreview {
    image: String,
    revision: u64,
    left: u32,
    top: i64,
    width: u32,
    height: u32,
    display_scale: f64,
}

impl ScrollStatus {
    fn new(id: uuid::Uuid) -> Self {
        Self {
            session_id: id,
            phase: "starting",
            width: 0,
            height: 0,
            revision: 0,
            frames: 0,
            detail_preview: None,
            viewport_top: 0,
            viewport_height: 0,
            content_origin: 0,
            can_save_partial: false,
            message: None,
            segments: 0,
            auto_scroll: false,
            auto_supported: false,
            notice: None,
            escape_unavailable: false,
        }
    }
}

pub(crate) fn supported() -> bool {
    #[cfg(target_os = "linux")]
    {
        !crate::capture::linux::is_wayland()
    }
    #[cfg(not(target_os = "linux"))]
    {
        cfg!(any(target_os = "macos", windows))
    }
}
fn session_windows_gone(app: &AppHandle, session: &Session) -> bool {
    session
        .window_labels
        .iter()
        .all(|label| app.get_webview_window(label).is_none())
}

fn active_session(app: &AppHandle) -> Option<Arc<Session>> {
    let state = app.state::<AppState>();
    let session = state.scroll_capture.0.lock().unwrap().clone()?;
    // A teardown that exceeded its bounded wait can finish later. Reconcile
    // the native registry before the next action without leaving a stuck gate.
    if session.cleanup_complete.load(Ordering::Acquire)
        && state
            .scroll_capture
            .release_closed(session.id, session_windows_gone(app, &session))
    {
        return None;
    }
    Some(session)
}

pub(crate) fn ensure_idle(app: &AppHandle) -> Result<(), String> {
    if active_session(app).is_some() {
        Err("Finish the current scrolling capture first.".into())
    } else {
        Ok(())
    }
}
pub(crate) fn show_if_active(app: &AppHandle) -> bool {
    let Some(session) = active_session(app) else {
        return false;
    };
    // Repeat shortcuts use the same capture-policy gate as startup, including
    // a region guide that stayed hidden after native exclusion failed.
    session.show_windows(|label, role| {
        platform::show_window_without_activation(app, label, role);
    });
    true
}

/// Esc cancels and Enter finishes while a scrolling capture owns them.
pub(crate) fn handle_shortcut(app: &AppHandle, shortcut: &Shortcut, event: ShortcutState) -> bool {
    let escape = *shortcut == Shortcut::new(None, Code::Escape);
    let enter = *shortcut == Shortcut::new(None, Code::Enter);
    if !escape && !enter {
        return false;
    }
    let Some(state) = app.try_state::<AppState>() else {
        return false;
    };
    let active = state.scroll_capture.0.lock().unwrap().clone();
    let Some(session) = active else {
        return false;
    };
    if event == ShortcutState::Pressed {
        if escape {
            let _ = session.requests.lock().unwrap().cancel();
        } else if !session.closing.load(Ordering::Acquire) {
            std::mem::drop(tauri::async_runtime::spawn(async move {
                if let Err(error) =
                    finish_session(Arc::clone(&session), false, CompletionDestination::Preview).await
                {
                    log::info!("[scroll] Enter did not finish: {error}");
                    if let Some(notice) = notice_for(&error) {
                        session.status.lock().unwrap().notice = Some(notice);
                    }
                }
            }));
        }
    }
    true
}
fn watch_session_window(window: &WebviewWindow, session_id: uuid::Uuid) {
    let app = window.app_handle().clone();
    window.on_window_event(move |event| {
        if matches!(event, tauri::WindowEvent::Destroyed) {
            if let Some(state) = app.try_state::<AppState>() {
                state.scroll_capture.cancel_owned(session_id);
            }
        }
    });
}

fn owner(window: &WebviewWindow, app: &AppHandle, id: uuid::Uuid) -> Result<Arc<Session>, String> {
    if window.label() != PANEL {
        return Err("This command is unavailable from this window.".into());
    }
    // A delayed command from an older panel must not operate on its replacement.
    let url = window.url().map_err(|_| INACTIVE.to_string())?;
    if !url
        .query_pairs()
        .any(|(key, value)| key == "sessionId" && value == id.to_string())
    {
        return Err(INACTIVE.into());
    }
    app.state::<AppState>().scroll_capture.get(id)
}
#[tauri::command]
pub fn scroll_capture_status(
    window: WebviewWindow,
    app: AppHandle,
    session_id: uuid::Uuid,
) -> Result<ScrollStatus, String> {
    let session = owner(&window, &app, session_id)?;
    let result = session.status.lock().unwrap().clone();
    Ok(result)
}

/// The panel's 自動捲動 switch. It also becomes the next capture's default.
#[tauri::command]
pub fn set_scroll_capture_auto(
    window: WebviewWindow,
    app: AppHandle,
    session_id: uuid::Uuid,
    on: bool,
) -> Result<bool, String> {
    let session = owner(&window, &app, session_id)?;
    session.set_auto(on);
    if let Err(error) = crate::state::save_scroll_auto(&app, on) {
        log::warn!("[scroll] could not remember automatic scrolling: {error}");
    }
    log::info!("[scroll] automatic scrolling {}", if on { "on" } else { "off" });
    Ok(session.auto.load(Ordering::Acquire))
}
/// Physical coordinates submitted to the native window after clamping.
/// Native position writes can apply after the command returns; only the
/// WindowEvent::Moved callback reports the window's observed position.
#[derive(Clone, Copy, Serialize)]
pub struct ScrollPanelPosition {
    x: i32,
    y: i32,
}

#[tauri::command]
pub fn move_scroll_capture_panel(
    window: WebviewWindow,
    app: AppHandle,
    session_id: uuid::Uuid,
    x: f64,
    y: f64,
) -> Result<ScrollPanelPosition, String> {
    let session = owner(&window, &app, session_id)?;
    {
        let requests = session.requests.lock().unwrap();
        if requests.cancelled || requests.saving {
            return Err(INACTIVE.into());
        }
    }
    let geometry = session.panel_geometry;
    let (x, y) = panel_position(geometry, x, y, cfg!(any(target_os = "macos", windows)))
        .ok_or_else(|| {
            "The scrolling capture panel cannot be moved to that position.".to_string()
        })?;
    // No session/capture mutex is held across a native window write. The owned
    // window handle cannot target a replacement session after this one closes.
    #[cfg(target_os = "macos")]
    let position = tauri::LogicalPosition::new(
        f64::from(x) / geometry.backing_scale,
        f64::from(y) / geometry.backing_scale,
    );
    #[cfg(not(target_os = "macos"))]
    let position = tauri::PhysicalPosition::new(x, y);
    window
        .set_position(position)
        .map_err(|error| error.to_string())?;
    Ok(ScrollPanelPosition { x, y })
}

#[tauri::command]
pub fn cancel_scroll_capture(
    window: WebviewWindow,
    app: AppHandle,
    session_id: uuid::Uuid,
) -> Result<(), String> {
    owner(&window, &app, session_id)?
        .requests
        .lock()
        .unwrap()
        .cancel()
}
#[tauri::command]
pub async fn finish_scroll_capture(
    window: WebviewWindow,
    app: AppHandle,
    session_id: uuid::Uuid,
    allow_partial: bool,
    pin_on_top: Option<bool>,
) -> Result<(), String> {
    let destination = if pin_on_top.unwrap_or(false) {
        CompletionDestination::Pin
    } else {
        CompletionDestination::Preview
    };
    finish_session(owner(&window, &app, session_id)?, allow_partial, destination).await
}

/// Local CLI controls bind the currently active session before scheduling work.
/// They share the panel's request state machine and cannot save a partial image.
pub(crate) fn cancel_active(app: &AppHandle) -> Result<(), String> {
    let session = active_control_session(app)?;
    let result = session.requests.lock().unwrap().cancel();
    result
}

pub(crate) fn finish_active(
    app: AppHandle,
) -> impl std::future::Future<Output = Result<(), String>> + Send + 'static {
    let session = active_control_session(&app);
    async move { finish_session(session?, false, CompletionDestination::Preview).await }
}

fn active_control_session(app: &AppHandle) -> Result<Arc<Session>, String> {
    active_session(app)
        .filter(|session| !session.closing.load(Ordering::Acquire))
        .ok_or_else(|| INACTIVE.to_string())
}

async fn finish_session(
    session: Arc<Session>,
    allow_partial: bool,
    destination: CompletionDestination,
) -> Result<(), String> {
    if session.closing.load(Ordering::Acquire) {
        return Err(INACTIVE.into());
    }
    let (reply, receive) = mpsc::channel();
    session.requests.lock().unwrap().finish(FinishRequest {
        since: Instant::now(),
        allow_partial,
        destination,
        reply,
    })?;
    session.status.lock().unwrap().phase = "finishing";
    // The capture worker acknowledges the final-frame check and save. No UI
    // event loop is blocked while native capture delivers its final frames.
    tauri::async_runtime::spawn_blocking(move || {
        receive.recv().unwrap_or_else(|_| Err(INACTIVE.into()))
    })
    .await
    .map_err(|_| INACTIVE.to_string())?
}

#[tauri::command]
pub async fn start_scroll_capture(
    window: WebviewWindow,
    app: AppHandle,
    capture_id: uuid::Uuid,
    selection: RectDto,
) -> Result<(), String> {
    let label = window.label().to_string();
    tauri::async_runtime::spawn_blocking(move || {
        start(
            app,
            label,
            capture_id,
            Rect::new(selection.x, selection.y, selection.width, selection.height),
        )
    })
    .await
    .map_err(|error| format!("Could not start scrolling capture: {error}"))?
}

fn start(app: AppHandle, label: String, id: uuid::Uuid, selection: Rect) -> Result<(), String> {
    if !supported() {
        return Err("Scrolling capture is unavailable in this desktop session.".into());
    }
    // Read monitors before taking the capture locks: the query may wait for
    // the main thread, which must never wait on those locks in turn.
    let monitors = app.available_monitors().unwrap_or_default();
    let auto_supported = cfg!(windows);
    let auto_on = auto_supported && crate::state::load_scroll_auto(&app);
    let (capture, frame, compact, control) = {
        let state = app.state::<AppState>();
        let _transition = state.library_transition.lock().unwrap();
        let mut active = state.scroll_capture.0.lock().unwrap();
        if active.is_some() {
            return Err("Finish the current scrolling capture first.".into());
        }
        let mut flow = state.capture.lock().unwrap();
        let session = flow
            .session
            .as_ref()
            .ok_or_else(|| "No active capture session.".to_string())?;
        if session.capture_id != id || !session.overlay_labels.contains(&label) {
            return Err("Capture command is only available to its overlay.".into());
        }
        if session.annotation.is_some() {
            return Err("Start scrolling capture before adding annotations.".into());
        }
        let pixels =
            scroll::pixel_region(&session.display, selection).map_err(|error| error.to_string())?;
        ScrollDocument::new(pixels.width, pixels.height).map_err(|error| error.to_string())?;
        let work = local_work_area(
            &monitors,
            session.display.screen_frame,
            session.display.backing_scale,
        );
        let (frame, compact) = panel_frame_in(
            session.display.screen_frame,
            work,
            selection,
            cfg!(any(target_os = "macos", windows)),
        )
        .ok_or_else(|| {
            "Leave room outside the selection for scrolling capture controls.".to_string()
        })?;
        let screen = session.display.screen_frame;
        let session_id = uuid::Uuid::new_v4();
        log::info!(
            "[scroll] start selection={}x{} panel={}x{} at {},{} compact={compact} auto={auto_on}",
            selection.width,
            selection.height,
            frame.width,
            frame.height,
            frame.x - screen.x,
            frame.y - screen.y,
        );
        let mut status = ScrollStatus::new(session_id);
        status.auto_scroll = auto_on;
        status.auto_supported = auto_supported;
        let control = Arc::new(Session {
            id: session_id,
            requests: Mutex::new(Requests::default()),
            status: Mutex::new(status),
            window_labels: session
                .overlay_labels
                .iter()
                .cloned()
                .chain([PANEL.to_string(), REGION.to_string()])
                .collect(),
            region_showable: AtomicBool::new(false),
            panel_showable: AtomicBool::new(false),
            closing: AtomicBool::new(false),
            cleanup_complete: AtomicBool::new(false),
            auto_supported,
            auto: AtomicBool::new(auto_on),
            auto_generation: AtomicU64::new(0),
            panel_geometry: PanelGeometry {
                screen,
                selection: Rect::new(
                    screen.x + selection.x,
                    screen.y + selection.y,
                    selection.width,
                    selection.height,
                ),
                width: frame.width,
                height: frame.height,
                backing_scale: session.display.backing_scale,
            },
        });
        let capture = flow.session.take().unwrap();
        *active = Some(Arc::clone(&control));
        (capture, frame, compact, control)
    };
    crate::microphone::stop();
    crate::commands::invalidate_capture_resources(&app, &capture);
    let mut owned = OwnedKeys::default();
    let setup = (|| -> Result<ScrollSource, StartupFailure> {
        if control.requests.lock().unwrap().cancelled {
            return Err(StartupFailure::cancelled());
        }
        // Another app can hold Esc as a system-wide key (12/25: Claude's
        // screen control does). Cancel still works from the panel, so start
        // anyway and tell the user to use the button instead.
        let shortcut = Shortcut::new(None, Code::Escape);
        let mut escape_ok = true;
        if !app.global_shortcut().is_registered(shortcut) {
            match app.global_shortcut().register(shortcut) {
                Ok(()) => owned.escape = true,
                Err(error) => {
                    log::warn!("[scroll] Esc is held by another app, cancel with the panel: {error}");
                    escape_ok = false;
                    control.status.lock().unwrap().escape_unavailable = true;
                }
            }
        }
        // Enter is only a shortcut for Done: the button still works without it.
        let enter = Shortcut::new(None, Code::Enter);
        if !app.global_shortcut().is_registered(enter) {
            match app.global_shortcut().register(enter) {
                Ok(()) => owned.enter = true,
                Err(error) => log::warn!("[scroll] could not register Enter for Done: {error}"),
            }
        }
        // Resolve while the frozen overlay still holds the original stacking
        // order. Closing it or activating the pre-capture app can raise a
        // different, overlapping window before the source is bound.
        let target = scroll::resolve_target(&capture.display, selection)
            .map_err(|error| StartupFailure::new(StartupStage::SourceSelection, error))?;
        if control.requests.lock().unwrap().cancelled {
            return Err(StartupFailure::cancelled());
        }
        let labels = capture.overlay_labels.clone();
        let source_pid = match target {
            scroll::ScrollTarget::Window { owner_pid, .. } => u32::try_from(owner_pid).ok(),
            scroll::ScrollTarget::Display => capture.return_pid,
        };
        let session_id = control.id;
        let scale = capture.display.backing_scale;
        let screen = capture.display.screen_frame;
        let window_control = Arc::clone(&control);
        startup_ui(&app, move |app| {
            for label in labels {
                if let Some(window) = app.get_webview_window(&label) {
                    window.hide().map_err(|error| {
                        StartupFailure::new(StartupStage::OverlayTransition, error)
                    })?;
                    window.close().map_err(|error| {
                        StartupFailure::new(StartupStage::OverlayTransition, error)
                    })?;
                }
            }
            // A live, passive hole retains the selected area's position while
            // every wheel, gesture and click goes directly to the source app.
            // Create it before the panel so controls stay above the dimming.
            let region = WebviewWindowBuilder::new(
                &app,
                REGION,
                WebviewUrl::App(
                    format!(
                        "index.html?window=scroll-capture-region&x={}&y={}&width={}&height={}{}",
                        selection.x,
                        selection.y,
                        selection.width,
                        selection.height,
                        if escape_ok { "" } else { "&esc=0" }
                    )
                    .into(),
                ),
            )
            .title("阿梓喵截")
            .inner_size(screen.width, screen.height)
            .position(screen.x, screen.y)
            .visible(false)
            .focused(false)
            .focusable(false)
            .decorations(false)
            .transparent(true)
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .shadow(false)
            .build()
            .map_err(|error| StartupFailure::new(StartupStage::RegionWindow, error))?;
            watch_session_window(&region, session_id);
            platform::place_transient_window(&region, screen, scale)
                .map_err(|error| StartupFailure::new(StartupStage::RegionPlacement, error))?;
            region.set_ignore_cursor_events(true).map_err(|error| {
                StartupFailure::new(StartupStage::RegionPointerPassthrough, error)
            })?;
            #[cfg(windows)]
            {
                window_control.prepare_windows_region_guide(
                    || platform::windows::require_window_capture_exclusion(&region),
                    || platform::windows::hide_window_for_capture(&region),
                )?;
                platform::windows::pin_webview_to_display_scale(&region, scale);
            }
            #[cfg(not(windows))]
            {
                platform::set_window_capture_excluded(&app, REGION, true);
                window_control
                    .region_showable
                    .store(true, Ordering::Release);
            }
            let panel = WebviewWindowBuilder::new(
                &app,
                PANEL,
                WebviewUrl::App(
                    format!(
                        "index.html?window=scroll-capture&sessionId={session_id}&compact={}",
                        u8::from(compact)
                    )
                    .into(),
                ),
            )
            .title("阿梓喵截")
            .inner_size(frame.width, frame.height)
            .position(frame.x, frame.y)
            .visible(false)
            .focused(false)
            .focusable(false)
            .decorations(false)
            .transparent(true)
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .shadow(false)
            .build()
            .map_err(|error| StartupFailure::new(StartupStage::PanelWindow, error))?;
            watch_session_window(&panel, session_id);
            platform::place_transient_window(&panel, frame, scale)
                .map_err(|error| StartupFailure::new(StartupStage::PanelPlacement, error))?;
            #[cfg(windows)]
            platform::windows::require_window_capture_exclusion(&panel)
                .map_err(|error| StartupFailure::new(StartupStage::PanelExclusion, error))?;
            #[cfg(not(windows))]
            platform::set_window_capture_excluded(&app, PANEL, true);
            window_control.panel_showable.store(true, Ordering::Release);
            window_control.show_windows(|label, role| {
                platform::show_window_without_activation(&app, label, role);
            });
            if let Some(pid) = source_pid {
                platform::activate_application(pid);
            }
            Ok(())
        })?;
        // Let the source repaint after the frozen overlay has gone. This is a
        // one-time startup wait on this worker, never a per-scroll input delay.
        if control.requests.lock().unwrap().cancelled {
            return Err(StartupFailure::cancelled());
        }
        std::thread::sleep(Duration::from_millis(120));
        if control.requests.lock().unwrap().cancelled {
            return Err(StartupFailure::cancelled());
        }
        scroll::start(&capture.display, selection, &target)
            .map_err(|error| StartupFailure::new(StartupStage::CaptureStream, error))
    })();
    let source = match setup {
        Ok(source) => source,
        Err(error) => {
            cleanup(&app, &control, &capture, owned, None);
            let cancelled = control.requests.lock().unwrap().cancelled;
            if let Some(message) = error.notice(cancelled) {
                crate::state::emit_notice(&app, message.into(), "exclamationmark.triangle".into());
                log::warn!("[scroll] startup failed: {}", error.diagnostic());
            }
            return Err(if cancelled {
                INACTIVE.into()
            } else {
                error.diagnostic()
            });
        }
    };
    // Transfer ownership only after all fallible setup has completed. Keeping
    // the session in this closure ensures native streams stop on every exit.
    let worker_app = app.clone();
    let worker_control = Arc::clone(&control);
    // Spawn through Tauri's blocking pool; unlike a fallible thread spawn it
    // cannot strand the captured origin after ownership has moved.
    std::mem::drop(tauri::async_runtime::spawn_blocking(move || {
        let mut source = source;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run(
                &worker_app,
                &worker_control,
                &capture,
                selection,
                &mut source,
            )
        }));
        if let Err(error) = source.stop() {
            log::warn!("[scroll] stop failed: {error:#}");
        }
        let preview = match result {
            Ok(preview) => preview,
            Err(_) => {
                log::error!("[scroll] worker panicked");
                None
            }
        };
        cleanup(&worker_app, &worker_control, &capture, owned, preview);
    }));
    Ok(())
}

struct Stitcher {
    document: ScrollDocument,
    connected: bool,
    /// 最後一張畫面整個對不上已拼好的內容（不是只有幾列待確認）。
    unmatched: bool,
    limited: bool,
    revision: u64,
    last_motion: Instant,
    last_sequence: u64,
    last_captured_at: Option<Instant>,
    dropped: u64,
    detail_follows_top: bool,
    /// 真的接上新內容的次數；0 表示只看過框選那一格。
    segments: u32,
}
impl Stitcher {
    fn new(width: u32, height: u32) -> Result<Self, String> {
        Ok(Self {
            document: ScrollDocument::new(width, height).map_err(|e| e.to_string())?,
            connected: false,
            unmatched: false,
            limited: false,
            revision: 0,
            last_motion: Instant::now(),
            last_sequence: 0,
            last_captured_at: None,
            dropped: 0,
            detail_follows_top: true,
            segments: 0,
        })
    }
    fn accept(&mut self, frame: ScrollFrame, session: &Session) -> Result<(), String> {
        if frame.sequence <= self.last_sequence
            || self
                .last_captured_at
                .is_some_and(|time| frame.captured_at < time)
        {
            return Err("Scrolling capture frames arrived out of order.".into());
        }
        self.last_sequence = frame.sequence;
        self.last_captured_at = Some(frame.captured_at);
        if frame.dropped_frames != self.dropped {
            log::debug!(
                "[scroll] queue drops={} frame_age_ms={}",
                frame.dropped_frames,
                frame.captured_at.elapsed().as_millis()
            );
            self.dropped = frame.dropped_frames;
        }
        let previous_viewport_top = self.document.origin() + i64::from(self.document.viewport().0);
        let previous_height = self.document.dimensions().1;
        let update = self
            .document
            .push(rgba(frame)?)
            .map_err(|e| e.to_string())?;
        if update != ScrollUpdate::Unchanged {
            self.last_motion = Instant::now();
        }
        let was_connected = self.connected;
        self.unmatched = matches!(update, ScrollUpdate::Unmatched | ScrollUpdate::LimitReached);
        self.connected = !self.unmatched && !self.document.has_unresolved_patches();
        self.limited = update == ScrollUpdate::LimitReached;
        // Only accepted pixels move the detail crop. An unmatched incoming
        // view must never replace the last confirmed region in the preview.
        // Count by real growth, not by update kind: the first move often also
        // trims a fixed edge (12/25 test window) and reports Reframed while
        // the stitched image did get longer.
        let grew = !matches!(
            update,
            ScrollUpdate::Started | ScrollUpdate::Unmatched | ScrollUpdate::LimitReached
        ) && self.document.dimensions().1 > previous_height;
        if grew {
            self.segments += 1;
        }
        match update {
            ScrollUpdate::Extended { top, bottom } if top > 0 || bottom > 0 => {
                self.detail_follows_top = top > 0;
            }
            ScrollUpdate::Located | ScrollUpdate::Reframed => {
                let next_top = self.document.origin() + i64::from(self.document.viewport().0);
                if next_top != previous_viewport_top {
                    self.detail_follows_top = next_top < previous_viewport_top;
                }
            }
            _ => {}
        }
        let mut status = session.status.lock().unwrap();
        // Body reframing can remove fixed viewport edges from either end;
        // the document owns its signed origin, not accumulated UI deltas.
        status.content_origin = self.document.origin();
        if matches!(
            update,
            ScrollUpdate::Started | ScrollUpdate::Extended { .. } | ScrollUpdate::Reframed
        ) {
            self.revision += 1;
        }
        (status.width, status.height) = self.document.dimensions();
        (status.viewport_top, status.viewport_height) = self.document.viewport();
        status.frames = self.document.frame_count();
        status.revision = self.revision;
        status.segments = self.segments;
        if grew {
            status.notice = None;
        }
        if matches!(
            update,
            ScrollUpdate::Started | ScrollUpdate::Extended { .. } | ScrollUpdate::Reframed
        ) || was_connected != self.connected
        {
            log::debug!(
                "[scroll] update={update:?} connected={} patches={} size={}x{} origin={} viewport={}+{}",
                self.connected,
                self.document.has_unresolved_patches(),
                status.width,
                status.height,
                status.content_origin,
                status.viewport_top,
                status.viewport_height
            );
        }
        if status.phase != "finishing" {
            self.set_phase(&mut status);
        }
        Ok(())
    }
    fn set_phase(&self, status: &mut ScrollStatus) {
        status.phase = if self.limited {
            "limit"
        } else if self.connected {
            "capturing"
        } else if self.document.frame_count() == 0 {
            "starting"
        } else {
            "reconnecting"
        };
        status.message = None;
        status.can_save_partial =
            self.document.frame_count() > 0 && (!self.connected || self.limited);
    }
    fn first_frame_timed_out(&self, elapsed: Duration) -> bool {
        self.last_sequence == 0 && elapsed > Duration::from_secs(8)
    }

    fn reset_source_sequence(&mut self) {
        self.last_sequence = 0;
        self.last_captured_at = None;
        self.dropped = 0;
    }
}

/// Turns 自動捲動 decisions into wheel input inside the selected frame.
struct AutoDriver {
    logic: AutoScroll,
    generation: u64,
    /// Where the cursor was when this run last sent the wheel. Any other
    /// position means the user took the mouse back.
    placed: Option<(i32, i32)>,
    finishing: Option<mpsc::Receiver<Result<(), String>>>,
}

impl AutoDriver {
    fn new() -> Self {
        Self {
            logic: AutoScroll::new(),
            generation: u64::MAX,
            placed: None,
            finishing: None,
        }
    }

    fn drive(&mut self, app: &AppHandle, session: &Session, stitcher: &Stitcher) {
        if let Some(receive) = &self.finishing {
            match receive.try_recv() {
                Ok(Ok(())) | Err(mpsc::TryRecvError::Empty) => return,
                Ok(Err(error)) => {
                    self.finishing = None;
                    log::info!("[scroll] automatic finish did not save: {error}");
                    session.pause_auto(notice_for(&error).unwrap_or(AUTO_LOST));
                    return;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.finishing = None;
                    return;
                }
            }
        }
        let generation = session.auto_generation.load(Ordering::Acquire);
        if generation != self.generation {
            self.generation = generation;
            self.logic = AutoScroll::new();
            self.placed = None;
        }
        if !session.auto.load(Ordering::Acquire) {
            return;
        }
        {
            let requests = session.requests.lock().unwrap();
            if requests.cancelled || requests.finishing || requests.saving {
                return;
            }
        }
        let origin = stitcher.document.origin();
        let (_, height) = stitcher.document.dimensions();
        let (viewport_top, viewport_height) = stitcher.document.viewport();
        let observation = auto_scroll::Observation {
            now: Instant::now(),
            has_frame: stitcher.document.frame_count() > 0,
            connected: stitcher.connected,
            pending: !stitcher.unmatched && stitcher.document.has_unresolved_patches(),
            limited: stitcher.limited,
            since_motion: stitcher.last_motion.elapsed(),
            document_bottom: origin + i64::from(height),
            viewport_top: origin + i64::from(viewport_top),
            viewport_height,
        };
        match self.logic.next(observation) {
            auto_scroll::Action::Wait => {}
            auto_scroll::Action::Scroll(notches) => {
                if !self.place_cursor(app, session) {
                    return;
                }
                if !send_wheel(notches) {
                    log::warn!("[scroll] Windows did not accept the wheel input");
                    session.pause_auto(AUTO_NO_MOTION);
                }
            }
            auto_scroll::Action::Finish => {
                let (reply, receive) = mpsc::channel();
                // At the length limit only the connected part can be saved,
                // exactly like the panel's 儲存已擷取區域.
                let accepted = session.requests.lock().unwrap().finish(FinishRequest {
                    since: Instant::now(),
                    allow_partial: stitcher.limited,
                    destination: CompletionDestination::Preview,
                    reply,
                });
                match accepted {
                    Ok(()) => {
                        session.status.lock().unwrap().phase = "finishing";
                        self.finishing = Some(receive);
                        log::info!(
                            "[scroll] automatic scrolling reached the end after {} steps",
                            self.logic.steps()
                        );
                    }
                    Err(error) => log::info!("[scroll] automatic finish skipped: {error}"),
                }
            }
            auto_scroll::Action::Pause(reason) => {
                log::info!(
                    "[scroll] automatic scrolling paused: {reason:?} after {} steps",
                    self.logic.steps()
                );
                session.pause_auto(match reason {
                    auto_scroll::Pause::NoMotion => AUTO_NO_MOTION,
                    auto_scroll::Pause::Lost => AUTO_LOST,
                });
            }
        }
    }

    /// The wheel goes to the window under the cursor. Put the cursor inside
    /// the frame (never on the panel) once; afterwards, a moved cursor means
    /// the user wants to scroll by hand.
    #[cfg(windows)]
    fn place_cursor(&mut self, app: &AppHandle, session: &Session) -> bool {
        let Some(cursor) = platform::windows::cursor_position() else {
            return false;
        };
        if let Some(placed) = self.placed {
            // A hand resting on the mouse jitters a few pixels; only a real
            // move means the user wants to take over.
            if (cursor.0 - placed.0).abs() + (cursor.1 - placed.1).abs() > 30 {
                log::info!("[scroll] automatic scrolling paused: the mouse moved");
                session.pause_auto(AUTO_MOUSE_MOVED);
                return false;
            }
            return true;
        }
        let geometry = session.panel_geometry;
        let selection = physical_rect(geometry.selection, geometry.backing_scale);
        let panel = app.get_webview_window(PANEL).and_then(|window| {
            let position = window.outer_position().ok()?;
            let size = window.outer_size().ok()?;
            Some(PixelRect {
                left: position.x,
                top: position.y,
                right: position.x.saturating_add(size.width as i32),
                bottom: position.y.saturating_add(size.height as i32),
            })
        });
        if !wheel_point_usable(selection, panel, cursor) {
            let Some(point) = wheel_point(selection, panel) else {
                session.pause_auto(AUTO_NO_MOTION);
                return false;
            };
            platform::windows::set_cursor_position(point.0, point.1);
        }
        self.placed = platform::windows::cursor_position();
        self.placed.is_some()
    }

    #[cfg(not(windows))]
    fn place_cursor(&mut self, _app: &AppHandle, session: &Session) -> bool {
        session.pause_auto(AUTO_NO_MOTION);
        false
    }
}

#[cfg(windows)]
fn send_wheel(notches: i32) -> bool {
    platform::windows::send_mouse_wheel(notches)
}

#[cfg(not(windows))]
fn send_wheel(_notches: i32) -> bool {
    false
}

/// Virtual-desktop physical pixels, right/bottom exclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PixelRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

impl PixelRect {
    fn contains(self, (x, y): (i32, i32)) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
fn physical_rect(rect: Rect, scale: f64) -> PixelRect {
    PixelRect {
        left: (rect.x * scale).ceil() as i32,
        top: (rect.y * scale).ceil() as i32,
        right: ((rect.x + rect.width) * scale).floor() as i32,
        bottom: ((rect.y + rect.height) * scale).floor() as i32,
    }
}

/// Keep a margin from the frame and the panel so a hover outline or the
/// panel's own scroll area never receives the wheel.
#[cfg_attr(not(windows), allow(dead_code))]
fn wheel_point_usable(selection: PixelRect, panel: Option<PixelRect>, point: (i32, i32)) -> bool {
    const MARGIN: i32 = 8;
    let inner = PixelRect {
        left: selection.left + MARGIN,
        top: selection.top + MARGIN,
        right: selection.right - MARGIN,
        bottom: selection.bottom - MARGIN,
    };
    inner.contains(point)
        && !panel.is_some_and(|panel| {
            PixelRect {
                left: panel.left - MARGIN,
                top: panel.top - MARGIN,
                right: panel.right + MARGIN,
                bottom: panel.bottom + MARGIN,
            }
            .contains(point)
        })
}

/// The frame's centre, or the centre of the largest part beside the panel.
#[cfg_attr(not(windows), allow(dead_code))]
fn wheel_point(selection: PixelRect, panel: Option<PixelRect>) -> Option<(i32, i32)> {
    let centre = |rect: PixelRect| ((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2);
    let mut candidates = vec![centre(selection)];
    if let Some(panel) = panel {
        candidates.extend([
            centre(PixelRect { right: panel.left.min(selection.right), ..selection }),
            centre(PixelRect { left: panel.right.max(selection.left), ..selection }),
            centre(PixelRect { bottom: panel.top.min(selection.bottom), ..selection }),
            centre(PixelRect { top: panel.bottom.max(selection.top), ..selection }),
        ]);
    }
    candidates
        .into_iter()
        .find(|point| wheel_point_usable(selection, panel, *point))
}

fn run(
    app: &AppHandle,
    session: &Arc<Session>,
    capture: &CaptureSession,
    selection: Rect,
    source: &mut ScrollSource,
) -> Option<CompletedCapture> {
    let mut stitcher = Stitcher::new(source.width, source.height).ok()?;
    let mut auto = AutoDriver::new();
    let preview = preview_worker(Arc::clone(session));
    let mut last_preview = Instant::now() - Duration::from_secs(1);
    let mut detail_key = None;
    let mut source_started = Instant::now();
    let mut frozen = false;
    let mut source_failed = false;
    loop {
        if session.requests.lock().unwrap().cancelled {
            return None;
        }
        let mut queue_empty = frozen;
        if !frozen {
            // Drain in chronological batches, retaining all bridge frames. A
            // finishing request may proceed only after the backlog is empty.
            let first = source.receiver.recv_timeout(Duration::from_millis(25));
            match first {
                Ok(frame) => {
                    if let Err(error) = stitcher.accept(frame, session) {
                        log::warn!("[scroll] {error}");
                        source_failed = true;
                    }
                    // Bound each batch by elapsed work as well as count. A
                    // difficult text frame must not starve Cancel/status/Done
                    // behind a backlog while native scrolling continues.
                    let batch_started = Instant::now();
                    for _ in 0..8 {
                        if batch_started.elapsed() >= Duration::from_millis(40)
                            || session.requests.lock().unwrap().cancelled
                        {
                            break;
                        }
                        match source.receiver.try_recv() {
                            Ok(frame) => {
                                if let Err(error) = stitcher.accept(frame, session) {
                                    log::warn!("[scroll] {error}");
                                    source_failed = true;
                                    break;
                                }
                            }
                            Err(mpsc::TryRecvError::Empty) => {
                                queue_empty = true;
                                break;
                            }
                            Err(mpsc::TryRecvError::Disconnected) => {
                                source_failed = true;
                                break;
                            }
                        }
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    queue_empty = true;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    source_failed = true;
                }
            }
            if let Some(error) = source.unexpected_failure() {
                log::warn!("[scroll] source failed: {error}");
                source_failed = true;
            }
            if stitcher.first_frame_timed_out(source_started.elapsed()) {
                log::warn!("[scroll] no complete first frame");
                source_failed = true;
            }
            if source_failed {
                let _ = source.stop();
                frozen = true;
                queue_empty = true;
                let mut status = session.status.lock().unwrap();
                status.phase = "failed";
                status.message = Some(SOURCE_FAILED);
                status.can_save_partial = stitcher.document.frame_count() > 0;
            }
        } else {
            std::thread::sleep(Duration::from_millis(25));
        }
        let origin = session.status.lock().unwrap().content_origin;
        let region = detail_region(
            stitcher.document.dimensions(),
            stitcher.document.viewport(),
            stitcher.detail_follows_top,
        );
        let next_detail_key = region.map(|region| (stitcher.revision, origin, region));
        if next_detail_key != detail_key && last_preview.elapsed() >= Duration::from_millis(200) {
            if let Some(sender) = preview.as_ref() {
                let submitted = sender.try_submit(|| {
                    region.and_then(|region| {
                        stitcher
                            .document
                            .preview_region(0, region.top, region.width, region.height)
                            .map(|image| DetailFrame {
                                revision: stitcher.revision,
                                left: 0,
                                top: origin + i64::from(region.top),
                                display_scale: capture.display.backing_scale,
                                image,
                            })
                    })
                });
                if submitted {
                    detail_key = next_detail_key;
                }
            }
            last_preview = Instant::now();
        }
        if !frozen {
            auto.drive(app, session, &stitcher);
        }
        let request = {
            let mut requests = session.requests.lock().unwrap();
            let ready = requests.finish.as_ref().is_some_and(|request| {
                request.since.elapsed() >= Duration::from_millis(150)
                    && queue_empty
                    && (frozen
                        || request.allow_partial
                        || !stitcher.connected
                        || stitcher.limited
                        || stitcher.last_motion.elapsed() >= Duration::from_millis(100)
                        || request.since.elapsed() >= Duration::from_millis(1500))
            });
            if ready {
                requests.finish.take()
            } else {
                None
            }
        };
        let Some(request) = request else {
            continue;
        };
        if !frozen
            && !request.allow_partial
            && stitcher.connected
            && stitcher.last_motion.elapsed() < Duration::from_millis(100)
        {
            stitcher.set_phase(&mut session.status.lock().unwrap());
            session.requests.lock().unwrap().finish_failed();
            let _ = request
                .reply
                .send(Err(KEEP_STILL.into()));
            continue;
        }
        if !frozen && !request.allow_partial && stitcher.segments == 0 {
            // Only the selected frame was seen. Saving it would look like a
            // scrolling capture that silently did nothing.
            log::info!(
                "[scroll] Done refused: nothing stitched yet (frames={})",
                stitcher.document.frame_count()
            );
            {
                let mut status = session.status.lock().unwrap();
                stitcher.set_phase(&mut status);
                status.notice = Some(NOT_SCROLLED);
            }
            session.requests.lock().unwrap().finish_failed();
            let _ = request.reply.send(Err(NOT_SCROLLED.into()));
            continue;
        }
        if !frozen {
            // Stop closes native production, then drain the final completed
            // callbacks. This includes frames queued after the Done click.
            let stopped = match source.stop() {
                Ok(()) => true,
                Err(error) => {
                    log::warn!("[scroll] final stop failed: {error:#}");
                    source_failed = true;
                    false
                }
            };
            frozen = true;
            // A timed-out native shutdown can still own a live producer. Its
            // uncertain tail must not extend the document or keep this loop
            // draining indefinitely; retain the already verified partial area.
            if stopped {
                while let Ok(frame) = source.receiver.try_recv() {
                    if let Err(error) = stitcher.accept(frame, session) {
                        log::warn!("[scroll] final frame failed: {error}");
                        source_failed = true;
                    }
                }
            }
            if source.unexpected_failure().is_some() {
                source_failed = true;
            }
        }
        if session.requests.lock().unwrap().cancelled {
            let _ = request.reply.send(Err(INACTIVE.into()));
            return None;
        }
        if !request.allow_partial && (source_failed || !stitcher.connected || stitcher.limited) {
            // Keep the document and reopen live sampling so the user can
            // naturally return through an unmatched area and continue.
            if !source_failed {
                match scroll::start(&capture.display, selection, &source.target) {
                    Ok(next) => {
                        *source = next;
                        frozen = false;
                        source_started = Instant::now();
                        stitcher.reset_source_sequence();
                    }
                    Err(error) => {
                        log::warn!("[scroll] resume failed: {error:#}");
                        source_failed = true;
                    }
                }
            }
            let mut status = session.status.lock().unwrap();
            stitcher.set_phase(&mut status);
            if source_failed {
                status.phase = "failed";
                status.message = Some(SOURCE_FAILED);
                status.can_save_partial = stitcher.document.frame_count() > 0;
            }
            drop(status);
            session.requests.lock().unwrap().finish_failed();
            let _ = request.reply.send(Err(RECONNECT.into()));
            continue;
        }
        let Some(image) = stitcher.document.image() else {
            let mut status = session.status.lock().unwrap();
            status.phase = "failed";
            status.message = Some(SOURCE_FAILED);
            drop(status);
            session.requests.lock().unwrap().finish_failed();
            let _ = request
                .reply
                .send(Err(NOTHING_CAPTURED.into()));
            continue;
        };
        {
            let mut requests = session.requests.lock().unwrap();
            if requests.cancelled {
                let _ = request.reply.send(Err(INACTIVE.into()));
                return None;
            }
            requests.saving = true;
        }
        session.status.lock().unwrap().phase = "saving";
        let size = image.dimensions();
        log::info!(
            "[scroll] saving {}x{} segments={} frames={} partial={}",
            size.0,
            size.1,
            stitcher.segments,
            stitcher.document.frame_count(),
            request.allow_partial
        );
        let result = encode(image)
            .and_then(|png| crate::commands::save_scroll_capture(app, capture, &png, size));
        match result {
            Ok(preview) => {
                if let Some(asset_id) = preview.asset_id.as_ref()
                    .and_then(|id| uuid::Uuid::parse_str(id).ok())
                {
                    let geometry = session.panel_geometry;
                    let selection = Rect::new(
                        geometry.selection.x - geometry.screen.x,
                        geometry.selection.y - geometry.screen.y,
                        geometry.selection.width,
                        geometry.selection.height,
                    );
                    app.state::<AppState>().capture_pin_placements.lock().unwrap().remember(
                        asset_id,
                        crate::core::pin_placement::CapturePinPlacement::new(
                            geometry.screen, selection, geometry.backing_scale,
                            (i64::from(size.0), i64::from(size.1)),
                        ),
                    );
                }
                let _ = request.reply.send(Ok(()));
                return Some(CompletedCapture { preview, destination: request.destination });
            }
            Err(error) => {
                log::warn!("[scroll] save failed: {error}");
                session.requests.lock().unwrap().finish_failed();
                let mut status = session.status.lock().unwrap();
                status.phase = "failed";
                status.message = Some(SAVE_FAILED);
                status.can_save_partial = source_failed || !stitcher.connected || stitcher.limited;
                // Sampling stays stopped. Retrying writes this exact document;
                // fresh frames cannot erase the error or change the result.
                let _ = request.reply.send(Err(SAVE_FAILED.into()));
            }
        }
    }
}

fn rgba(frame: ScrollFrame) -> Result<RgbaImage, String> {
    let row = frame.width as usize * 4;
    if frame.stride < row || frame.pixels.len() < frame.stride.saturating_mul(frame.height as usize)
    {
        return Err("The scrolling capture frame is incomplete.".into());
    }
    let mut image = RgbaImage::new(frame.width, frame.height);
    for (source, target) in frame
        .pixels
        .chunks_exact(frame.stride)
        .take(frame.height as usize)
        .zip(image.as_mut().chunks_exact_mut(row))
    {
        for (bgra, rgba) in source
            .chunks_exact(4)
            .take(frame.width as usize)
            .zip(target.chunks_exact_mut(4))
        {
            rgba.copy_from_slice(&[bgra[2], bgra[1], bgra[0], 255]);
        }
    }
    Ok(image)
}
fn encode(image: RgbaImage) -> Result<Vec<u8>, String> {
    let mut bytes = Cursor::new(Vec::new());
    image
        .write_to(&mut bytes, ImageFormat::Png)
        .map_err(|error| error.to_string())?;
    Ok(bytes.into_inner())
}
const MAX_DETAIL_HEIGHT: u32 = 1536;
const MAX_DETAIL_PIXELS: u32 = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DetailRegion {
    top: u32,
    width: u32,
    height: u32,
}

fn detail_region(
    (width, document_height): (u32, u32),
    (viewport_top, viewport_height): (u32, u32),
    follows_top: bool,
) -> Option<DetailRegion> {
    if width == 0 || document_height == 0 || viewport_height == 0 {
        return None;
    }
    let height = MAX_DETAIL_HEIGHT
        .min(MAX_DETAIL_PIXELS / width)
        .min(document_height);
    if height == 0 {
        return None;
    }
    let top = if follows_top {
        viewport_top
    } else {
        viewport_top
            .saturating_add(viewport_height)
            .saturating_sub(height)
    }
    .min(document_height - height);
    Some(DetailRegion { top, width, height })
}

struct DetailFrame {
    revision: u64,
    left: u32,
    top: i64,
    display_scale: f64,
    image: RgbaImage,
}
fn encode_preview(image: RgbaImage) -> Option<String> {
    encode(image).ok().map(|bytes| {
        format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        )
    })
}

fn encode_detail(frame: DetailFrame) -> Option<DetailPreview> {
    let (width, height) = frame.image.dimensions();
    Some(DetailPreview {
        image: encode_preview(frame.image)?,
        revision: frame.revision,
        left: frame.left,
        top: frame.top,
        width,
        height,
        display_scale: frame.display_scale,
    })
}

fn publish_preview(status: &mut ScrollStatus, detail: Option<DetailPreview>) {
    if let Some(frame) = detail.filter(|frame| {
        status
            .detail_preview
            .as_ref()
            .is_none_or(|current| frame.revision >= current.revision)
    }) {
        // Revisited viewports can share a revision. The single FIFO worker
        // preserves their order while publishing all coordinates atomically.
        status.detail_preview = Some(frame);
    }
}

struct PreviewSender {
    sender: mpsc::SyncSender<DetailFrame>,
    available: Arc<AtomicBool>,
}
impl PreviewSender {
    fn try_submit(&self, build: impl FnOnce() -> Option<DetailFrame>) -> bool {
        // Reserve the encoder before copying preview pixels. A slow PNG encode
        // must not make the stitching thread repeatedly build discarded previews.
        if self
            .available
            .compare_exchange(true, false, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return false;
        }
        if build().is_some_and(|frame| self.sender.try_send(frame).is_ok()) {
            true
        } else {
            self.available.store(true, Ordering::Release);
            false
        }
    }
}

fn preview_worker(session: Arc<Session>) -> Option<PreviewSender> {
    // One reserved job, including the running encoder. The visible native
    // region has a fixed pixel budget and never clones the entire long image.
    let (sender, receiver) = mpsc::sync_channel::<DetailFrame>(1);
    let available = Arc::new(AtomicBool::new(true));
    let worker_available = Arc::clone(&available);
    std::thread::Builder::new()
        .name("kiri-scroll-preview".into())
        .spawn(move || {
            for frame in receiver {
                let detail = encode_detail(frame);
                publish_preview(&mut session.status.lock().unwrap(), detail);
                worker_available.store(true, Ordering::Release);
            }
        })
        .ok()
        .map(|_| PreviewSender { sender, available })
}

// The native event loop must stay free to process Close/Destroyed. This runs
// only on the capture worker, holds no session lock, and has a fixed deadline.
fn wait_for_window_removal(mut gone: impl FnMut() -> bool, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if gone() {
            return true;
        }
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return false;
        };
        std::thread::sleep(remaining.min(Duration::from_millis(10)));
    }
}

fn completion_after_teardown(
    mut completed: CompletedCapture,
    capture_windows_gone: bool,
) -> CompletedCapture {
    if completed.destination == CompletionDestination::Pin && !capture_windows_gone {
        // Keep the saved asset available, but do not open a reference while
        // capture windows still own their native resources. The completion
        // card retains its ordinary Pin action for an explicit later retry.
        completed.destination = CompletionDestination::Preview;
        completed.preview.title = "Could not pin this screenshot.".into();
    }
    completed
}

/// Global keys this session registered itself and must give back.
#[derive(Clone, Copy, Default)]
struct OwnedKeys {
    escape: bool,
    enter: bool,
}

fn cleanup(
    app: &AppHandle,
    session: &Session,
    capture: &CaptureSession,
    owned: OwnedKeys,
    completion: Option<CompletedCapture>,
) {
    session.closing.store(true, Ordering::Release);
    if owned.escape {
        let _ = app
            .global_shortcut()
            .unregister(Shortcut::new(None, Code::Escape));
    }
    if owned.enter {
        let _ = app
            .global_shortcut()
            .unregister(Shortcut::new(None, Code::Enter));
    }
    let labels = session.window_labels.clone();
    let monitor = ui(app, move |app| {
        let monitor = app
            .get_webview_window(PANEL)
            .and_then(|window| window.current_monitor().ok().flatten());
        for label in labels {
            if let Some(window) = app.get_webview_window(&label) {
                // Hide first: close() only enqueues a native request, even on
                // the main thread. Neither the mask nor the controls should
                // remain visible while that request is pending.
                #[cfg(windows)]
                let hidden = platform::windows::hide_window_for_capture(&window)
                    .map_err(|error| error.to_string());
                #[cfg(not(windows))]
                let hidden = window.hide().map_err(|error| error.to_string());
                if let Err(error) = hidden {
                    log::warn!("[scroll] could not hide {label}: {error}");
                }
                if let Err(error) = window.close() {
                    log::warn!("[scroll] could not close {label}: {error}");
                }
            }
        }
        Ok(monitor)
    })
    .ok()
    .flatten();
    if !wait_for_window_removal(
        || session_windows_gone(app, session),
        Duration::from_secs(2),
    ) {
        // A close listener can prevent CloseRequested. Force owned windows to
        // close once, then stop waiting; never spin or block the event loop.
        for label in &session.window_labels {
            if let Some(window) = app.get_webview_window(label) {
                if let Err(error) = window.destroy() {
                    log::warn!("[scroll] could not destroy {label}: {error}");
                }
            }
        }
        if !wait_for_window_removal(
            || session_windows_gone(app, session),
            Duration::from_secs(1),
        ) {
            log::warn!("[scroll] native window teardown is still pending");
        }
    }
    let capture_windows_gone = session_windows_gone(app, session);
    if !capture_windows_gone && completion.as_ref().is_some_and(|completed| {
        completed.destination == CompletionDestination::Pin
    }) {
        log::warn!("[scroll] saved screenshot could not be pinned while capture window teardown is pending");
    }
    let hidden = capture.hidden_windows.clone();
    let was_front = capture.was_kiri_frontmost;
    let pid = capture.return_pid;
    let _ = ui(app, move |app| {
        crate::commands::restore_capture_origin(&app, &hidden, was_front, pid);
        if let Some(completed) = completion {
            let completed = completion_after_teardown(completed, capture_windows_gone);
            crate::commands::present_saved_capture(
                &app,
                completed.preview,
                monitor,
                completed.destination == CompletionDestination::Pin,
            );
        }
        Ok(())
    });
    // Release only after both native deregistration and origin restoration.
    // If native teardown timed out, the next action reconciles this guard.
    session.cleanup_complete.store(true, Ordering::Release);
    app.state::<AppState>()
        .scroll_capture
        .release_closed(session.id, session_windows_gone(app, session));
}

// Keep native stage information inside the scheduled closure. Only a failure
// to dispatch the closure itself is a window-dispatch failure.
fn startup_ui<T: Send + 'static>(
    app: &AppHandle,
    task: impl FnOnce(AppHandle) -> Result<T, StartupFailure> + Send + 'static,
) -> Result<T, StartupFailure> {
    ui(app, move |app| Ok(task(app)))
        .map_err(|error| StartupFailure::detail(StartupStage::WindowDispatch, error))?
}

// WebView2 construction belongs off the Windows event loop. AppKit/GTK window
// creation belongs on it; callers of this helper are always background workers.
fn ui<T: Send + 'static>(
    app: &AppHandle,
    task: impl FnOnce(AppHandle) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    #[cfg(windows)]
    {
        task(app.clone())
    }
    #[cfg(not(windows))]
    {
        let (sender, receiver) = mpsc::channel();
        let handle = app.clone();
        app.run_on_main_thread(move || {
            let _ = sender.send(task(handle));
        })
        .map_err(|error| error.to_string())?;
        receiver
            .recv()
            .map_err(|_| "The window event loop stopped.".to_string())?
    }
}

/// Clamp before moving: X11 has no window exclusion, so even an intermediate
/// native position must keep the entire panel outside the selected content.
/// Work in whole physical pixels and round bounds inward to retain the gap at
/// fractional DPI, including displays with negative desktop coordinates.
fn panel_position(
    geometry: PanelGeometry,
    x: f64,
    y: f64,
    allow_inside: bool,
) -> Option<(i32, i32)> {
    let PanelGeometry {
        screen,
        selection,
        width,
        height,
        backing_scale: scale,
    } = geometry;
    if ![
        x,
        y,
        screen.x,
        screen.y,
        screen.width,
        screen.height,
        selection.x,
        selection.y,
        selection.width,
        selection.height,
        width,
        height,
        scale,
    ]
    .into_iter()
    .all(f64::is_finite)
        || scale <= 0.0
        || width <= 0.0
        || height <= 0.0
        || screen.width < width
        || screen.height < height
        || selection.width <= 0.0
        || selection.height <= 0.0
        || selection.x < screen.x
        || selection.y < screen.y
        || selection.x + selection.width > screen.x + screen.width
        || selection.y + selection.height > screen.y + screen.height
    {
        return None;
    }
    // ceil is deliberately conservative if the native size rounded a
    // fractional logical dimension upward when the window was created.
    let panel_width = (width * scale).ceil();
    let panel_height = (height * scale).ceil();
    let min_x = (screen.x * scale).ceil();
    let min_y = (screen.y * scale).ceil();
    let max_x = ((screen.x + screen.width) * scale).floor() - panel_width;
    let max_y = ((screen.y + screen.height) * scale).floor() - panel_height;
    if ![min_x, min_y, max_x, max_y].into_iter().all(f64::is_finite)
        || min_x > max_x
        || min_y > max_y
        || min_x < f64::from(i32::MIN)
        || min_y < f64::from(i32::MIN)
        || max_x > f64::from(i32::MAX)
        || max_y > f64::from(i32::MAX)
    {
        return None;
    }
    let project = |left: f64, top: f64, right: f64, bottom: f64| {
        if left > right || top > bottom {
            return None;
        }
        Some((x.round().clamp(left, right), y.round().clamp(top, bottom)))
    };
    if allow_inside {
        return project(min_x, min_y, max_x, max_y).map(|(x, y)| (x as i32, y as i32));
    }
    const GAP: f64 = 10.0;
    // Legal top-left positions form the union of four closed rectangles.
    // Projecting onto each and choosing the nearest never crosses the capture.
    [
        project(
            min_x,
            min_y,
            max_x.min(((selection.x - GAP) * scale).floor() - panel_width),
            max_y,
        ),
        project(
            min_x.max(((selection.x + selection.width + GAP) * scale).ceil()),
            min_y,
            max_x,
            max_y,
        ),
        project(
            min_x,
            min_y,
            max_x,
            max_y.min(((selection.y - GAP) * scale).floor() - panel_height),
        ),
        project(
            min_x,
            min_y.max(((selection.y + selection.height + GAP) * scale).ceil()),
            max_x,
            max_y,
        ),
    ]
    .into_iter()
    .flatten()
    .min_by(|a, b| {
        (a.0 - x)
            .hypot(a.1 - y)
            .total_cmp(&(b.0 - x).hypot(b.1 - y))
    })
    .map(|(x, y)| (x as i32, y as i32))
}

/// The monitor's usable area (without the taskbar), in the selection's
/// screen-relative coordinates. Unknown monitors use the whole screen.
fn local_work_area(monitors: &[tauri::Monitor], screen: Rect, backing_scale: f64) -> Rect {
    monitors
        .iter()
        .find(|monitor| {
            let position = monitor.position();
            let size = monitor.size();
            crate::core::recording_controls::monitor_contains_screen(
                screen,
                backing_scale,
                Rect::new(
                    f64::from(position.x),
                    f64::from(position.y),
                    f64::from(size.width),
                    f64::from(size.height),
                ),
                monitor.scale_factor(),
            )
        })
        .map(|monitor| {
            let area = monitor.work_area();
            let scale = monitor.scale_factor().max(1.0);
            work_in_screen(
                screen,
                Rect::new(
                    f64::from(area.position.x) / scale,
                    f64::from(area.position.y) / scale,
                    f64::from(area.size.width) / scale,
                    f64::from(area.size.height) / scale,
                ),
            )
        })
        .unwrap_or(Rect::new(0.0, 0.0, screen.width, screen.height))
}

/// Clip a global work area to the screen and make it screen-relative.
fn work_in_screen(screen: Rect, work: Rect) -> Rect {
    let full = Rect::new(0.0, 0.0, screen.width, screen.height);
    // f64::max/min silently drop NaN, so reject unusable input first.
    if ![work.x, work.y, work.width, work.height]
        .into_iter()
        .all(f64::is_finite)
    {
        return full;
    }
    let left = (work.x - screen.x).max(0.0);
    let top = (work.y - screen.y).max(0.0);
    let right = (work.x + work.width - screen.x).min(screen.width);
    let bottom = (work.y + work.height - screen.y).min(screen.height);
    if ![left, top, right, bottom].into_iter().all(f64::is_finite)
        || right - left < 1.0
        || bottom - top < 1.0
    {
        return full;
    }
    Rect::new(left, top, right - left, bottom - top)
}

#[cfg(test)]
fn panel_frame(screen: Rect, selection: Rect, allow_inside: bool) -> Option<(Rect, bool)> {
    panel_frame_in(
        screen,
        Rect::new(0.0, 0.0, screen.width, screen.height),
        selection,
        allow_inside,
    )
}

/// Prefer a preview outside the selected content, then compact controls.
/// Native window exclusion permits an inside fallback; X11 must leave room.
/// Every panel stays inside the work area, so the taskbar never covers it.
/// 12/25：選最大化視窗時（外面沒空間），框裡也放有預覽的面板，不再只給
/// 右下角一條沒有預覽、還被工作列壓住的小控制列。
fn panel_frame_in(
    screen: Rect,
    work: Rect,
    selection: Rect,
    allow_inside: bool,
) -> Option<(Rect, bool)> {
    const GAP: f64 = 10.0;
    const SIZES: [(f64, f64, bool); 3] = [
        (320.0, 400.0, false),
        (280.0, 360.0, false),
        (220.0, 76.0, true),
    ];
    let work = work_in_screen(
        Rect::new(0.0, 0.0, screen.width, screen.height),
        work,
    );
    let (work_right, work_bottom) = (work.x + work.width, work.y + work.height);
    let outside = |width: f64, height: f64| {
        let candidates = [
            (selection.x + selection.width + GAP, selection.y),
            (selection.x - width - GAP, selection.y),
            (selection.x, selection.y + selection.height + GAP),
            (selection.x, selection.y - height - GAP),
        ];
        candidates.into_iter().find_map(|(x, y)| {
            let x = x.clamp(work.x, (work_right - width).max(work.x));
            let y = y.clamp(work.y, (work_bottom - height).max(work.y));
            (width <= work.width
                && height <= work.height
                && (x + width + GAP <= selection.x
                    || x >= selection.x + selection.width + GAP
                    || y + height + GAP <= selection.y
                    || y >= selection.y + selection.height + GAP))
                .then_some((x, y))
        })
    };
    let inside = |width: f64, height: f64| {
        (allow_inside && width + GAP * 2.0 <= work.width && height + GAP * 2.0 <= work.height)
            .then_some((work_right - width - GAP, work_bottom - height - GAP))
    };
    // 12/25：預覽比「不蓋到框」重要。框外只塞得下小控制列時，先把有預覽的
    // 面板放進框裡（面板不會被截進去），兩邊都放不下才用小控制列。
    let (full, compact) = SIZES.split_at(2);
    let place = |sizes: &[(f64, f64, bool)], spot: &dyn Fn(f64, f64) -> Option<(f64, f64)>| {
        sizes.iter().find_map(|&(width, height, compact)| {
            spot(width, height)
                .map(|(x, y)| (Rect::new(screen.x + x, screen.y + y, width, height), compact))
        })
    };
    place(full, &outside)
        .or_else(|| place(full, &inside))
        .or_else(|| place(compact, &outside))
        .or_else(|| place(compact, &inside))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_diagnostic_retains_native_error_chain_and_failed_stage() {
        let cause = anyhow::anyhow!("Win32 error 87 (HRESULT 0x80070057)")
            .context("Could not exclude scrolling capture controls");
        let failure = StartupFailure::new(StartupStage::RegionExclusion, cause);
        let diagnostic = failure.diagnostic();
        assert!(diagnostic.starts_with("Could not exclude Kiri controls from scrolling capture."));
        assert!(diagnostic.contains("stage=exclude-region-window"));
        assert!(diagnostic.contains(
            "Could not exclude scrolling capture controls: Win32 error 87 (HRESULT 0x80070057)"
        ));
        assert_ne!(
            StartupStage::PanelExclusion.label(),
            StartupStage::RegionExclusion.label()
        );

        #[derive(Debug, thiserror::Error)]
        #[error("WebView2 initialization failed")]
        struct NativeWindowFailure(#[source] std::io::Error);
        let failure = StartupFailure::new(
            StartupStage::RegionWindow,
            NativeWindowFailure(std::io::Error::other("HRESULT 0x80004005")),
        );
        assert!(failure
            .diagnostic()
            .contains("WebView2 initialization failed: HRESULT 0x80004005"));
    }

    #[test]
    fn startup_exclusion_errors_distinguish_windows_version_composition_and_api_failure() {
        for stage in [StartupStage::RegionExclusion, StartupStage::PanelExclusion] {
            for message in [
                "Scrolling capture requires Windows 10 version 2004 or later.",
                "Scrolling capture requires desktop composition to exclude its controls.",
            ] {
                let failure = StartupFailure::detail(stage, format!("native policy: {message}"));
                assert_eq!(failure.notice(false), Some(message));
            }
            assert_eq!(
                StartupFailure::detail(stage, "SetWindowDisplayAffinity failed: 0x80070057")
                    .notice(false),
                Some("Could not exclude Kiri controls from scrolling capture.")
            );
        }
    }

    #[test]
    fn startup_window_and_stream_failures_produce_action_specific_notices() {
        for stage in [
            StartupStage::OverlayTransition,
            StartupStage::RegionWindow,
            StartupStage::RegionPlacement,
            StartupStage::RegionPointerPassthrough,
            StartupStage::PanelWindow,
            StartupStage::PanelPlacement,
            StartupStage::WindowDispatch,
        ] {
            let failure = StartupFailure::detail(stage, "WebView2 or native window failure");
            assert_eq!(
                failure.notice(false),
                Some("Could not create scrolling capture controls.")
            );
            assert!(failure.diagnostic().contains(stage.label()));
        }
        let failure =
            StartupFailure::detail(StartupStage::CaptureStream, "WGC start failed: 0x80004005");
        assert_eq!(
            failure.notice(false),
            Some("Could not start the scrolling capture stream.")
        );
        assert!(failure.diagnostic().contains("stage=start-capture-stream"));
        assert!(failure.diagnostic().contains("0x80004005"));
    }

    #[test]
    fn the_panel_learns_when_another_app_holds_escape() {
        let mut status = ScrollStatus::new(uuid::Uuid::nil());
        let json = serde_json::to_value(&status).unwrap();
        assert_eq!(json["escapeUnavailable"], serde_json::json!(false));
        status.escape_unavailable = true;
        let json = serde_json::to_value(&status).unwrap();
        assert_eq!(json["escapeUnavailable"], serde_json::json!(true));
        // A held Esc is no longer a reason the capture cannot start.
        assert!(StartupFailure::detail(StartupStage::SourceSelection, "x")
            .notice(false)
            .is_some_and(|notice| !notice.contains("Escape")));
    }

    #[test]
    fn startup_retains_existing_selection_messages() {
        let selection = "Select a scrolling area fully inside one application window.";
        assert_eq!(
            StartupFailure::detail(StartupStage::SourceSelection, selection).notice(false),
            Some(selection)
        );
        assert_eq!(
            StartupFailure::detail(StartupStage::SourceSelection, "source lookup timed out")
                .notice(false),
            Some("Could not start scrolling capture.")
        );
    }

    #[test]
    fn cancellation_never_emits_a_startup_failure_notice() {
        assert_eq!(StartupFailure::cancelled().notice(false), None);
        let failure = StartupFailure::detail(
            StartupStage::CaptureStream,
            "native startup returned after Escape",
        );
        assert_eq!(failure.notice(true), None);
        let session = lifecycle_session();
        session.requests.lock().unwrap().cancel().unwrap();
        assert_eq!(
            failure.notice(session.requests.lock().unwrap().cancelled),
            None
        );
    }
    fn test_panel_geometry() -> PanelGeometry {
        PanelGeometry {
            screen: Rect::new(0.0, 0.0, 1000.0, 800.0),
            selection: Rect::new(300.0, 200.0, 400.0, 400.0),
            width: 200.0,
            height: 100.0,
            backing_scale: 1.0,
        }
    }

    fn lifecycle_session() -> Arc<Session> {
        let id = uuid::Uuid::new_v4();
        Arc::new(Session {
            id,
            requests: Mutex::new(Requests::default()),
            status: Mutex::new(ScrollStatus::new(id)),
            panel_geometry: test_panel_geometry(),
            window_labels: vec![PANEL.to_string(), REGION.to_string()],
            region_showable: AtomicBool::new(false),
            panel_showable: AtomicBool::new(false),
            closing: AtomicBool::new(false),
            cleanup_complete: AtomicBool::new(false),
            auto_supported: false,
            auto: AtomicBool::new(false),
            auto_generation: AtomicU64::new(0),
        })
    }

    #[test]
    fn unexcluded_region_stays_hidden_when_session_windows_are_reshown() {
        let session = lifecycle_session();
        let mut hides = 0;
        assert!(session
            .prepare_windows_region_guide(
                || anyhow::bail!("Could not exclude scrolling capture controls: 0x80070008"),
                || {
                    hides += 1;
                    Ok(())
                },
            )
            .is_ok());
        assert_eq!(hides, 1);
        session.panel_showable.store(true, Ordering::Release);
        let mut shown = Vec::new();
        for _ in 0..2 {
            session.show_windows(|label, role| shown.push((label.to_string(), role)));
        }
        assert_eq!(
            shown,
            vec![(PANEL.to_string(), TransientWindowRole::RecordingControls); 2]
        );
    }

    #[test]
    fn region_exclusion_failure_cannot_continue_without_confirmed_hide() {
        let session = lifecycle_session();
        let failure = session
            .prepare_windows_region_guide(
                || anyhow::bail!("Could not exclude scrolling capture controls: 0x80070008"),
                || anyhow::bail!("HideWindow failed: 0x80070057"),
            )
            .expect_err("an unconfirmed hidden region must abort startup");
        let diagnostic = failure.diagnostic();
        assert!(diagnostic.contains("stage=exclude-region-window"));
        assert!(diagnostic.contains("0x80070008"));
        assert!(diagnostic
            .contains("could not keep region guide hidden: HideWindow failed: 0x80070057"));
        session.show_windows(|_, _| panic!("failed startup must not show either window"));
    }

    #[test]
    fn window_show_policy_waits_for_exclusion_and_preserves_normal_teardown() {
        let session = lifecycle_session();
        session.show_windows(|_, _| panic!("pending windows must stay hidden"));
        assert!(session
            .prepare_windows_region_guide(|| Ok(()), || panic!("excluded guide needs no hiding"))
            .is_ok());
        let mut shown = Vec::new();
        session.show_windows(|label, role| shown.push((label.to_string(), role)));
        assert_eq!(
            shown,
            vec![(REGION.to_string(), TransientWindowRole::ScrollCaptureRegion)]
        );
        session.panel_showable.store(true, Ordering::Release);
        shown.clear();
        session.show_windows(|label, role| shown.push((label.to_string(), role)));
        assert_eq!(
            shown,
            vec![
                (REGION.to_string(), TransientWindowRole::ScrollCaptureRegion),
                (PANEL.to_string(), TransientWindowRole::RecordingControls),
            ]
        );
        session.closing.store(true, Ordering::Release);
        session.show_windows(|_, _| panic!("teardown must not reshow either window"));
    }

    #[test]
    fn destroyed_window_cancels_only_its_own_running_session() {
        let session = lifecycle_session();
        let state = ScrollCaptureState(Mutex::new(Some(Arc::clone(&session))));
        state.cancel_owned(uuid::Uuid::new_v4());
        assert!(!session.requests.lock().unwrap().cancelled);
        state.cancel_owned(session.id);
        assert!(session.requests.lock().unwrap().cancelled);
    }

    #[test]
    fn expected_teardown_does_not_reclassify_startup_failure_as_cancellation() {
        let session = lifecycle_session();
        let state = ScrollCaptureState(Mutex::new(Some(Arc::clone(&session))));
        session.closing.store(true, Ordering::Release);
        state.cancel_owned(session.id);
        assert!(!session.requests.lock().unwrap().cancelled);
    }

    #[test]
    fn close_acknowledgement_does_not_release_session_before_native_removal() {
        let session = lifecycle_session();
        let state = ScrollCaptureState(Mutex::new(Some(Arc::clone(&session))));
        session.closing.store(true, Ordering::Release);
        session.cleanup_complete.store(true, Ordering::Release);
        assert!(!state.release_closed(session.id, false));
        assert!(
            state.is_active(),
            "queued close still owns its window labels"
        );
        assert!(state.release_closed(session.id, true));
        assert!(!state.is_active());
    }

    #[test]
    fn native_removal_does_not_release_before_origin_restoration_finishes() {
        let session = lifecycle_session();
        let state = ScrollCaptureState(Mutex::new(Some(Arc::clone(&session))));
        session.closing.store(true, Ordering::Release);
        assert!(!state.release_closed(session.id, true));
        session.cleanup_complete.store(true, Ordering::Release);
        assert!(state.release_closed(session.id, true));
    }

    #[test]
    fn late_destroyed_and_cleanup_cannot_cancel_or_release_replacement_session() {
        let old = lifecycle_session();
        let state = ScrollCaptureState(Mutex::new(Some(Arc::clone(&old))));
        old.closing.store(true, Ordering::Release);
        old.cleanup_complete.store(true, Ordering::Release);
        assert!(state.release_closed(old.id, true));
        let current = lifecycle_session();
        *state.0.lock().unwrap() = Some(Arc::clone(&current));
        state.cancel_owned(old.id);
        assert!(!state.release_closed(old.id, true));
        assert_eq!(state.get(current.id).unwrap().id, current.id);
        assert!(!current.requests.lock().unwrap().cancelled);
    }

    #[test]
    fn native_removal_wait_observes_progress_and_has_a_deadline() {
        let mut observations = 0;
        assert!(wait_for_window_removal(
            || {
                observations += 1;
                observations == 2
            },
            Duration::from_secs(1)
        ));
        assert_eq!(observations, 2);
        assert!(!wait_for_window_removal(|| false, Duration::ZERO));
        assert!(wait_for_window_removal(|| true, Duration::ZERO));
    }

    #[test]
    fn direct_pin_requires_removed_capture_windows_and_otherwise_retains_retryable_asset() {
        for capture_windows_gone in [false, true] {
            for destination in [CompletionDestination::Preview, CompletionDestination::Pin] {
                for copied in [false, true] {
                    let preview = CompletionPreviewDto {
                        id: "completed-scroll".into(),
                        phase: "ready".into(),
                        asset_id: Some("744c9acd-645c-4211-8901-093193625282".into()),
                        kind: "image".into(),
                        title: if copied { "Copied and Saved" } else { "Saved — Copy Failed" }.into(),
                        detail: "1200 × 5400".into(),
                        gif_eligible: false,
                        copied,
                    };
                    let mut expected_preview = serde_json::to_value(&preview).unwrap();
                    let pin_blocked = destination == CompletionDestination::Pin && !capture_windows_gone;
                    if pin_blocked {
                        expected_preview["title"] = "Could not pin this screenshot.".into();
                    }
                    let completed = completion_after_teardown(
                        CompletedCapture { preview, destination }, capture_windows_gone,
                    );
                    assert_eq!(completed.destination,
                        if pin_blocked { CompletionDestination::Preview } else { destination });
                    assert_eq!(serde_json::to_value(completed.preview).unwrap(), expected_preview,
                        "teardown fallback must preserve the saved asset, copied state and ready card");
                }
            }
        }
    }

    #[test]
    fn panel_moves_use_physical_pixels_and_clamp_negative_origin_displays() {
        let geometry = PanelGeometry {
            screen: Rect::new(-1600.0, 80.0, 1600.0, 960.0),
            selection: Rect::new(-1500.0, 160.0, 1000.0, 700.0),
            width: 280.0,
            height: 360.0,
            backing_scale: 1.25,
        };
        assert_eq!(
            panel_position(geometry, -1800.25, 111.49, true),
            Some((-1800, 111))
        );
        assert_eq!(
            panel_position(geometry, -9999.0, -9999.0, true),
            Some((-2000, 100))
        );
        assert_eq!(
            panel_position(geometry, 9999.0, 9999.0, true),
            Some((-350, 850))
        );
        let full = PanelGeometry {
            selection: geometry.screen,
            ..geometry
        };
        assert_eq!(
            panel_position(full, -1800.0, 111.0, true),
            Some((-1800, 111))
        );
        assert!(panel_position(full, -1800.0, 111.0, false).is_none());
    }

    #[test]
    fn x11_panel_moves_choose_the_nearest_available_outside_region() {
        let geometry = test_panel_geometry();
        assert_eq!(
            panel_position(geometry, 470.0, 350.0, false),
            Some((710, 350))
        );
        assert_eq!(
            panel_position(geometry, 350.0, 190.0, false),
            Some((350, 90))
        );
        assert_eq!(
            panel_position(geometry, 120.0, 350.0, false),
            Some((90, 350))
        );
        assert_eq!(
            panel_position(geometry, 350.0, 580.0, false),
            Some((350, 610))
        );
        assert_eq!(
            panel_position(geometry, 950.0, 760.0, false),
            Some((800, 700))
        );
        let edge = PanelGeometry {
            selection: Rect::new(0.0, 0.0, 790.0, 800.0),
            ..geometry
        };
        assert_eq!(panel_position(edge, 100.0, 200.0, false), Some((800, 200)));
        let no_room = PanelGeometry {
            selection: Rect::new(0.0, 0.0, 791.0, 800.0),
            ..geometry
        };
        assert!(panel_position(no_room, 100.0, 200.0, false).is_none());
    }

    #[test]
    fn x11_fractional_dpi_rounding_never_reduces_the_capture_gap() {
        let geometry = PanelGeometry {
            screen: Rect::new(-1000.0, -400.0, 1000.0, 800.0),
            selection: Rect::new(-700.3, -200.7, 400.1, 400.2),
            backing_scale: 1.25,
            ..test_panel_geometry()
        };
        for x in (-1500..500).step_by(37) {
            for y in (-800..800).step_by(53) {
                let (x, y) = panel_position(geometry, f64::from(x), f64::from(y), false).unwrap();
                let x = f64::from(x) / geometry.backing_scale;
                let y = f64::from(y) / geometry.backing_scale;
                assert!(x >= geometry.screen.x && y >= geometry.screen.y);
                assert!(x + geometry.width <= geometry.screen.x + geometry.screen.width);
                assert!(y + geometry.height <= geometry.screen.y + geometry.screen.height);
                assert!(
                    x + geometry.width + 10.0 <= geometry.selection.x
                        || x >= geometry.selection.x + geometry.selection.width + 10.0
                        || y + geometry.height + 10.0 <= geometry.selection.y
                        || y >= geometry.selection.y + geometry.selection.height + 10.0
                );
            }
        }
    }

    #[test]
    fn panel_moves_reject_invalid_coordinates_or_unrepresentable_geometry() {
        let geometry = test_panel_geometry();
        for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(panel_position(geometry, invalid, 100.0, true).is_none());
            assert!(panel_position(geometry, 100.0, invalid, false).is_none());
        }
        for scale in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::MAX] {
            assert!(panel_position(
                PanelGeometry {
                    backing_scale: scale,
                    ..geometry
                },
                0.0,
                0.0,
                true
            )
            .is_none());
        }
        assert!(panel_position(
            PanelGeometry {
                width: 1001.0,
                ..geometry
            },
            0.0,
            0.0,
            true
        )
        .is_none());
        assert!(panel_position(
            PanelGeometry {
                selection: Rect::new(-1.0, 0.0, 10.0, 10.0),
                ..geometry
            },
            0.0,
            0.0,
            true
        )
        .is_none());
    }

    #[test]
    fn controls_stay_outside_capture_including_negative_screen_coordinates() {
        let screen = Rect::new(-1400.0, -200.0, 1400.0, 900.0);
        let (frame, compact) =
            panel_frame(screen, Rect::new(50.0, 30.0, 1040.0, 800.0), false).unwrap();
        assert!(!compact);
        assert_eq!(frame.x, -300.0);
        assert_eq!((frame.width, frame.height), (280.0, 360.0));
        let (wide_frame, compact) =
            panel_frame(screen, Rect::new(50.0, 30.0, 900.0, 800.0), false).unwrap();
        assert!(!compact);
        assert_eq!((wide_frame.width, wide_frame.height), (320.0, 400.0));
        assert!(wide_frame.x >= screen.x + 50.0 + 900.0 + 10.0);
        let (_, compact) =
            panel_frame(screen, Rect::new(0.0, 100.0, 1400.0, 800.0), false).unwrap();
        assert!(compact);
        assert!(panel_frame(screen, Rect::new(0.0, 0.0, 1400.0, 900.0), false).is_none());
    }
    #[test]
    fn full_display_controls_require_exclusion_and_fit_the_display() {
        // 12/25: a full-display selection keeps the preview panel when it
        // fits; only a display too small for it falls back to compact controls.
        for (screen, size, expect_compact) in [
            (Rect::new(-1400.0, -200.0, 1400.0, 900.0), (320.0, 400.0), false),
            (Rect::new(1920.0, 300.0, 240.0, 96.0), (220.0, 76.0), true),
        ] {
            let selection = Rect::new(0.0, 0.0, screen.width, screen.height);
            // X11 has no native control exclusion and must fail safely.
            assert!(panel_frame(screen, selection, false).is_none());
            // SCK/WGC may use capture-excluded controls inside a
            // full-display selection, including at negative desktop origins.
            let (panel, compact) = panel_frame(screen, selection, true).unwrap();
            assert_eq!(compact, expect_compact);
            assert_eq!((panel.width, panel.height), size);
            assert!(panel.x >= screen.x && panel.y >= screen.y);
            assert!(panel.x + panel.width <= screen.x + screen.width);
            assert!(panel.y + panel.height <= screen.y + screen.height);
        }
    }

    #[test]
    fn a_maximized_window_gets_the_preview_panel_above_the_taskbar() {
        // 使用者 12/25 的情況：1920×1080 螢幕、工作列 48 px、選最大化的視窗。
        let screen = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        let work = Rect::new(0.0, 0.0, 1920.0, 1032.0);
        let selection = Rect::new(0.0, 0.0, 1920.0, 1032.0);
        let (panel, compact) = panel_frame_in(screen, work, selection, true).unwrap();
        assert!(!compact, "the preview must be shown");
        assert_eq!((panel.width, panel.height), (320.0, 400.0));
        assert!(panel.y + panel.height <= 1032.0, "never under the taskbar: {panel:?}");
        assert!(panel.x + panel.width <= 1920.0);
        // A smaller frame still gets the panel outside it, inside the work area.
        let (outside, compact) =
            panel_frame_in(screen, work, Rect::new(400.0, 500.0, 800.0, 520.0), true).unwrap();
        assert!(!compact);
        assert_eq!(outside.x, 1210.0, "right of the frame");
        assert!(outside.y + outside.height <= 1032.0, "{outside:?}");
        // A taskbar on the left keeps the inside panel to its right.
        let left_bar = Rect::new(60.0, 0.0, 1860.0, 1080.0);
        let (panel, _) =
            panel_frame_in(screen, left_bar, Rect::new(60.0, 0.0, 1860.0, 1080.0), true).unwrap();
        assert!(panel.x >= 60.0);
    }

    #[test]
    fn room_for_only_the_small_bar_outside_puts_the_preview_panel_inside() {
        // 12/25 實測：框 1910×841、框外下方只剩 162 px，原本選了沒有預覽的小控制列。
        let screen = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        let work = Rect::new(0.0, 0.0, 1920.0, 1032.0);
        let selection = Rect::new(5.0, 32.0, 1910.0, 841.0);
        let (panel, compact) = panel_frame_in(screen, work, selection, true).unwrap();
        assert!(!compact, "the preview wins over staying outside the frame");
        assert_eq!(panel, Rect::new(1590.0, 622.0, 320.0, 400.0));
        // Without capture exclusion the panel must stay outside: the small bar.
        let (outside, compact) = panel_frame_in(screen, work, selection, false).unwrap();
        assert!(compact);
        assert_eq!((outside.width, outside.height), (220.0, 76.0));
        assert!(outside.y >= selection.y + selection.height, "{outside:?}");
        // A full-size panel that fits outside is still preferred to the inside.
        let (beside, compact) =
            panel_frame_in(screen, work, Rect::new(5.0, 32.0, 1400.0, 841.0), true).unwrap();
        assert!(!compact);
        assert!(beside.x >= 1415.0, "{beside:?}");
    }

    #[test]
    fn the_work_area_is_clipped_to_the_screen_or_ignored_when_unusable() {
        let screen = Rect::new(-1920.0, 0.0, 1920.0, 1080.0);
        assert_eq!(
            work_in_screen(screen, Rect::new(-1920.0, 0.0, 1920.0, 1040.0)),
            Rect::new(0.0, 0.0, 1920.0, 1040.0)
        );
        assert_eq!(
            work_in_screen(screen, Rect::new(-2000.0, -50.0, 4000.0, 2000.0)),
            Rect::new(0.0, 0.0, 1920.0, 1080.0)
        );
        for broken in [
            Rect::new(0.0, 0.0, 1920.0, 1080.0),
            Rect::new(-1920.0, 0.0, 0.0, 1080.0),
            Rect::new(f64::NAN, 0.0, 10.0, 10.0),
        ] {
            assert_eq!(work_in_screen(screen, broken), Rect::new(0.0, 0.0, 1920.0, 1080.0));
        }
    }

    #[test]
    fn automatic_wheel_input_targets_the_frame_and_never_the_panel() {
        let selection = PixelRect { left: 0, top: 0, right: 1920, bottom: 1032 };
        assert_eq!(wheel_point(selection, None), Some((960, 516)));
        // The panel sits over the centre: use the part of the frame beside it.
        let panel = PixelRect { left: 800, top: 300, right: 1120, bottom: 700 };
        let point = wheel_point(selection, Some(panel)).unwrap();
        assert!(wheel_point_usable(selection, Some(panel), point));
        assert!(!panel.contains(point));
        assert_eq!(point, (400, 516));
        // On the frame's edge or the panel, the cursor must be moved first.
        assert!(!wheel_point_usable(selection, Some(panel), (2, 516)));
        assert!(!wheel_point_usable(selection, Some(panel), (900, 500)));
        assert!(!wheel_point_usable(selection, Some(panel), (1125, 500)), "panel margin");
        assert!(wheel_point_usable(selection, Some(panel), (1500, 500)));
        // A frame fully covered by the panel has no point for the wheel.
        let tiny = PixelRect { left: 10, top: 10, right: 30, bottom: 30 };
        assert_eq!(wheel_point(tiny, Some(PixelRect { left: 0, top: 0, right: 40, bottom: 40 })), None);
        assert_eq!(
            physical_rect(Rect::new(-960.0, 10.25, 100.0, 50.0), 1.5),
            PixelRect { left: -1440, top: 16, right: -1290, bottom: 90 }
        );
    }

    #[test]
    fn enter_refusals_show_fixed_sentences_only() {
        assert_eq!(notice_for(NOT_SCROLLED), Some(NOT_SCROLLED));
        assert_eq!(notice_for(&format!("x {RECONNECT}")), Some(RECONNECT));
        assert_eq!(notice_for(KEEP_STILL), Some(KEEP_STILL));
        assert_eq!(notice_for("os error 5"), None);
        assert_eq!(notice_for(INACTIVE), None, "a closed session has no panel to show it");
    }

    #[test]
    fn panel_switch_and_pause_update_the_status_and_restart_the_scroller() {
        let mut session = Arc::into_inner(lifecycle_session()).unwrap();
        session.auto_supported = true;
        session.set_auto(true);
        assert!(session.auto.load(Ordering::Acquire));
        assert!(session.status.lock().unwrap().auto_scroll);
        let generation = session.auto_generation.load(Ordering::Acquire);
        session.pause_auto(AUTO_MOUSE_MOVED);
        assert!(!session.auto.load(Ordering::Acquire));
        assert!(session.auto_generation.load(Ordering::Acquire) > generation);
        {
            let status = session.status.lock().unwrap();
            assert!(!status.auto_scroll);
            assert_eq!(status.notice, Some(AUTO_MOUSE_MOVED));
        }
        session.set_auto(true);
        assert_eq!(session.status.lock().unwrap().notice, None, "turning it back on clears the reason");
        // A platform without automatic scrolling can never turn it on.
        session.auto_supported = false;
        session.set_auto(true);
        assert!(!session.auto.load(Ordering::Acquire));
        assert!(!session.status.lock().unwrap().auto_scroll);
    }

    #[test]
    fn detail_crop_keeps_native_width_and_follows_the_accepted_edge_within_budget() {
        assert_eq!(
            detail_region((1180, 8000), (3000, 1280), false),
            Some(DetailRegion {
                top: 2744,
                width: 1180,
                height: 1536
            })
        );
        assert_eq!(
            detail_region((1180, 8000), (3000, 1280), true),
            Some(DetailRegion {
                top: 3000,
                width: 1180,
                height: 1536
            })
        );
        // Very wide physical captures obey the independent 4 Mi-pixel budget.
        let wide = detail_region((8192, 8000), (2000, 1280), false).unwrap();
        assert_eq!(
            wide,
            DetailRegion {
                top: 2768,
                width: 8192,
                height: 512
            }
        );
        assert_eq!(wide.width * wide.height, MAX_DETAIL_PIXELS);
        assert_eq!(
            detail_region((1180, 1280), (0, 1280), false).unwrap().top,
            0
        );
        assert_eq!(
            detail_region((1180, 8000), (7800, 1280), true).unwrap().top,
            6464
        );
        assert!(detail_region((1180, 0), (0, 0), true).is_none());
    }

    #[test]
    fn detail_png_and_coordinates_publish_as_one_snapshot_even_when_encoding_lags() {
        let image = RgbaImage::from_fn(37, 69, |x, y| {
            image::Rgba([x as u8, y as u8, (x + y) as u8, 255])
        });
        let encoded = encode_detail(DetailFrame {
            revision: 5,
            left: 0,
            top: -404,
            display_scale: 2.0,
            image: image.clone(),
        })
        .unwrap();
        let png = base64::engine::general_purpose::STANDARD
            .decode(
                encoded
                    .image
                    .strip_prefix("data:image/png;base64,")
                    .unwrap(),
            )
            .unwrap();
        assert_eq!(image::load_from_memory(&png).unwrap().to_rgba8(), image);
        assert_eq!(
            (
                encoded.width,
                encoded.height,
                encoded.top,
                encoded.display_scale
            ),
            (37, 69, -404, 2.0)
        );
        let mut status = ScrollStatus::new(uuid::Uuid::new_v4());
        status.content_origin = -808;
        status.revision = 7;
        publish_preview(&mut status, Some(encoded.clone()));
        // Current document geometry must not relabel an older PNG.
        let detail = status.detail_preview.as_ref().unwrap();
        assert_eq!((detail.revision, detail.top), (5, -404));
        let mut revisited = encoded.clone();
        revisited.top = 120;
        publish_preview(&mut status, Some(revisited));
        assert_eq!(status.detail_preview.as_ref().unwrap().top, 120);
        let mut obsolete = encoded;
        obsolete.revision = 4;
        publish_preview(&mut status, Some(obsolete));
        publish_preview(&mut status, None);
        let retained = status.detail_preview.as_ref().unwrap();
        assert_eq!((retained.revision, retained.top), (5, 120));
        let png = base64::engine::general_purpose::STANDARD
            .decode(
                retained
                    .image
                    .strip_prefix("data:image/png;base64,")
                    .unwrap(),
            )
            .unwrap();
        assert_eq!(image::load_from_memory(&png).unwrap().to_rgba8(), image);
    }

    #[test]
    fn busy_preview_encoder_does_not_build_or_queue_more_images() {
        let (sender, receiver) = mpsc::sync_channel(1);
        let preview = PreviewSender {
            sender,
            available: Arc::new(AtomicBool::new(true)),
        };
        assert!(preview.try_submit(|| Some(DetailFrame {
            revision: 1,
            left: 0,
            top: 0,
            display_scale: 2.0,
            image: RgbaImage::new(1, 1),
        })));
        assert!(!preview.try_submit(|| panic!("a busy encoder must skip image construction")));
        receiver.recv().unwrap();
        // Receiving is not sufficient: the encoder must finish before a new
        // document snapshot can occupy memory or consume stitching time.
        assert!(!preview.try_submit(|| panic!("the running encode still owns the permit")));
        preview.available.store(true, Ordering::Release);
        assert!(!preview.try_submit(|| None));
        assert!(preview.available.load(Ordering::Acquire));
        drop(receiver);
        assert!(!preview.try_submit(|| Some(DetailFrame {
            revision: 1,
            left: 0,
            top: 0,
            display_scale: 2.0,
            image: RgbaImage::new(1, 1),
        })));
        assert!(preview.available.load(Ordering::Acquire));
    }

    #[test]
    fn cancellation_rejects_pending_finish_and_commit_is_single_flight() {
        let mut requests = Requests::default();
        let (reply, receive) = mpsc::channel();
        requests
            .finish(FinishRequest {
                since: Instant::now(),
                allow_partial: false,
                destination: CompletionDestination::Preview,
                reply,
            })
            .unwrap();
        requests.cancel().unwrap();
        assert!(receive.recv().unwrap().is_err());
        let (reply, _) = mpsc::channel();
        assert!(requests
            .finish(FinishRequest {
                since: Instant::now(),
                allow_partial: false,
                destination: CompletionDestination::Preview,
                reply
            })
            .is_err());
        let mut requests = Requests {
            saving: true,
            ..Requests::default()
        };
        assert!(requests.cancel().is_err());
    }
    #[test]
    fn pending_finish_stays_exclusive_while_native_stop_and_drain_owns_request() {
        let make_request = |destination| {
            let (reply, receive) = mpsc::channel();
            (
                FinishRequest {
                    since: Instant::now(),
                    allow_partial: false,
                    destination,
                    reply,
                },
                receive,
            )
        };
        for (first_destination, other_destination) in [
            (CompletionDestination::Preview, CompletionDestination::Pin),
            (CompletionDestination::Pin, CompletionDestination::Preview),
        ] {
            let mut requests = Requests::default();
            let (first, first_reply) = make_request(first_destination);
            requests.finish(first).unwrap();
            let in_flight = requests.finish.take().unwrap();
            let (duplicate, _) = make_request(other_destination);
            assert!(requests.finish(duplicate).is_err());
            assert_eq!(in_flight.destination, first_destination,
                "a competing action cannot change the accepted completion destination");
            assert!(
                requests.finish.is_none(),
                "an in-flight request must not enqueue a second save"
            );
            requests.finish_failed();
            in_flight.reply.send(Err("save failed".into())).unwrap();
            assert!(first_reply.recv().unwrap().is_err());
            let (retry, retry_reply) = make_request(other_destination);
            requests.finish(retry).unwrap();
            assert_eq!(requests.finish.as_ref().unwrap().destination, other_destination);
            requests.cancel().unwrap();
            assert_eq!(retry_reply.recv().unwrap().unwrap_err(), INACTIVE);
        }
    }

    #[test]
    fn partial_pin_is_rejected_without_claiming_the_finish_gate() {
        let mut requests = Requests::default();
        let (reply, _) = mpsc::channel();
        let error = requests.finish(FinishRequest {
            since: Instant::now(),
            allow_partial: true,
            destination: CompletionDestination::Pin,
            reply,
        }).unwrap_err();
        assert_eq!(error, PIN_PARTIAL);
        assert!(!requests.finishing && requests.finish.is_none());

        let (reply, _) = mpsc::channel();
        requests.finish(FinishRequest {
            since: Instant::now(),
            allow_partial: true,
            destination: CompletionDestination::Preview,
            reply,
        }).unwrap();
        assert!(requests.finishing);
    }

    #[test]
    fn restarting_a_source_has_its_own_first_frame_deadline_without_discarding_document() {
        let id = uuid::Uuid::new_v4();
        let session = Session {
            id,
            requests: Mutex::new(Requests::default()),
            status: Mutex::new(ScrollStatus::new(id)),
            panel_geometry: test_panel_geometry(),
            window_labels: vec![PANEL.to_string(), REGION.to_string()],
            region_showable: AtomicBool::new(false),
            panel_showable: AtomicBool::new(false),
            closing: AtomicBool::new(false),
            cleanup_complete: AtomicBool::new(false),
            auto_supported: false,
            auto: AtomicBool::new(false),
            auto_generation: AtomicU64::new(0),
        };
        let mut stitcher = Stitcher::new(32, 64).unwrap();
        assert!(!stitcher.first_frame_timed_out(Duration::from_secs(8)));
        assert!(stitcher.first_frame_timed_out(Duration::from_secs(9)));
        let pixels = vec![127; 32 * 64 * 4];
        let make_frame = || ScrollFrame {
            pixels: pixels.clone(),
            width: 32,
            height: 64,
            stride: 128,
            sequence: 1,
            captured_at: Instant::now(),
            dropped_frames: 0,
        };
        stitcher.accept(make_frame(), &session).unwrap();
        let saved = stitcher.document.image().unwrap();
        assert!(
            !stitcher.first_frame_timed_out(Duration::from_secs(60)),
            "idle SCK is healthy after its first frame"
        );
        stitcher.reset_source_sequence();
        assert_eq!(stitcher.document.frame_count(), 1);
        assert_eq!(stitcher.document.image().unwrap(), saved);
        assert!(
            stitcher.first_frame_timed_out(Duration::from_secs(9)),
            "an older document cannot mask a stalled replacement source"
        );
        stitcher.accept(make_frame(), &session).unwrap();
        assert!(!stitcher.first_frame_timed_out(Duration::from_secs(60)));
        assert_eq!(stitcher.document.image().unwrap(), saved);
    }

    #[test]
    fn growth_that_also_trims_a_fixed_edge_still_counts_as_a_segment() {
        let id = uuid::Uuid::new_v4();
        let session = Session {
            id,
            requests: Mutex::new(Requests::default()),
            status: Mutex::new(ScrollStatus::new(id)),
            panel_geometry: test_panel_geometry(),
            window_labels: vec![PANEL.to_string(), REGION.to_string()],
            region_showable: AtomicBool::new(false),
            panel_showable: AtomicBool::new(false),
            closing: AtomicBool::new(false),
            cleanup_complete: AtomicBool::new(false),
            auto_supported: false,
            auto: AtomicBool::new(false),
            auto_generation: AtomicU64::new(0),
        };
        let page = RgbaImage::from_fn(192, 900, |x, y| {
            let mut value = (u64::from(y) + 7).wrapping_mul(0x9e37_79b9);
            value ^= (u64::from(x) + 5).wrapping_mul(0x85eb_ca6b);
            value ^= value >> 16;
            image::Rgba([(value >> 3) as u8, (value >> 11) as u8, (value >> 19) as u8, 255])
        });
        // A window with a fixed 6 px bar on top: it never scrolls.
        let frame_at = |top, sequence| {
            let mut view = image::imageops::crop_imm(&page, 0, top, 192, 240).to_image();
            for y in 0..6 {
                for x in 0..192 {
                    view.put_pixel(x, y, image::Rgba([40, 40, 40, 255]));
                }
            }
            let mut pixels = view.into_raw();
            for pixel in pixels.chunks_exact_mut(4) {
                pixel.swap(0, 2);
            }
            ScrollFrame {
                pixels,
                width: 192,
                height: 240,
                stride: 192 * 4,
                sequence,
                captured_at: Instant::now(),
                dropped_frames: 0,
            }
        };
        let mut stitcher = Stitcher::new(192, 240).unwrap();
        stitcher.accept(frame_at(100, 1), &session).unwrap();
        let first_height = stitcher.document.dimensions().1;
        stitcher.accept(frame_at(220, 2), &session).unwrap();
        assert!(stitcher.connected);
        assert!(stitcher.document.dimensions().1 > first_height);
        assert_eq!(stitcher.segments, 1, "trimming the fixed bar must not hide the growth");
        assert_eq!(session.status.lock().unwrap().segments, 1);
        stitcher.accept(frame_at(340, 3), &session).unwrap();
        assert_eq!(stitcher.segments, 2);
    }

    #[test]
    fn revisiting_updates_detail_direction_without_growing_document_and_unmatched_keeps_pixels() {
        let id = uuid::Uuid::new_v4();
        let session = Session {
            id,
            requests: Mutex::new(Requests::default()),
            status: Mutex::new(ScrollStatus::new(id)),
            panel_geometry: test_panel_geometry(),
            window_labels: vec![PANEL.to_string(), REGION.to_string()],
            region_showable: AtomicBool::new(false),
            panel_showable: AtomicBool::new(false),
            closing: AtomicBool::new(false),
            cleanup_complete: AtomicBool::new(false),
            auto_supported: false,
            auto: AtomicBool::new(false),
            auto_generation: AtomicU64::new(0),
        };
        let page = RgbaImage::from_fn(192, 900, |x, y| {
            let mut value = (u64::from(y) + 1).wrapping_mul(0x9e37_79b9);
            value ^= (u64::from(x) + 3).wrapping_mul(0x85eb_ca6b);
            value ^= value >> 16;
            image::Rgba([
                (value >> 3) as u8,
                (value >> 11) as u8,
                (value >> 19) as u8,
                255,
            ])
        });
        let native_frame = |image: RgbaImage, sequence| {
            let (width, height) = image.dimensions();
            let mut pixels = image.into_raw();
            for pixel in pixels.chunks_exact_mut(4) {
                pixel.swap(0, 2);
            }
            ScrollFrame {
                pixels,
                width,
                height,
                stride: width as usize * 4,
                sequence,
                captured_at: Instant::now(),
                dropped_frames: 0,
            }
        };
        let frame_at = |top, sequence| {
            native_frame(
                image::imageops::crop_imm(&page, 0, top, 192, 240).to_image(),
                sequence,
            )
        };
        let mut stitcher = Stitcher::new(192, 240).unwrap();
        stitcher.accept(frame_at(300, 1), &session).unwrap();
        assert_eq!(stitcher.segments, 0, "the first frame alone is not a scrolling capture");
        stitcher.accept(frame_at(420, 2), &session).unwrap();
        assert_eq!(stitcher.segments, 1);
        assert_eq!(session.status.lock().unwrap().segments, 1);
        assert_eq!(stitcher.revision, 2);
        assert!(!stitcher.detail_follows_top);
        stitcher.accept(frame_at(360, 3), &session).unwrap();
        assert!(stitcher.connected);
        assert_eq!(stitcher.document.viewport(), (60, 240));
        assert_eq!(
            stitcher.revision, 2,
            "a revisit must not advance the document revision"
        );
        assert!(stitcher.detail_follows_top);
        let accepted_viewport = stitcher.document.viewport();
        let accepted = stitcher.document.preview_region(0, 0, 192, 360).unwrap();
        stitcher
            .accept(
                native_frame(
                    RgbaImage::from_pixel(192, 240, image::Rgba([0, 0, 0, 255])),
                    4,
                ),
                &session,
            )
            .unwrap();
        assert!(!stitcher.connected);
        assert_eq!(stitcher.revision, 2);
        assert_eq!(stitcher.segments, 1, "revisits and unmatched views add nothing");
        assert_eq!(stitcher.document.viewport(), accepted_viewport);
        assert_eq!(
            stitcher.document.preview_region(0, 0, 192, 360).unwrap(),
            accepted
        );
        session.status.lock().unwrap().notice = Some(NOT_SCROLLED);
        stitcher.accept(frame_at(180, 5), &session).unwrap();
        assert!(stitcher.connected);
        assert_eq!(stitcher.revision, 3);
        assert_eq!(stitcher.segments, 2, "growing upward is a segment too");
        assert_eq!(session.status.lock().unwrap().notice, None, "new content clears the reason");
        assert_eq!(session.status.lock().unwrap().content_origin, -120);
        assert_eq!(
            stitcher.document.preview_region(0, 0, 192, 480).unwrap(),
            image::imageops::crop_imm(&page, 0, 180, 192, 480).to_image()
        );
    }

    #[test]
    fn raw_frame_conversion_respects_stride_and_odd_dimensions() {
        let image = rgba(ScrollFrame {
            pixels: vec![3, 2, 1, 0, 6, 5, 4, 0, 9, 8, 7, 0, 99, 99, 99, 99],
            width: 3,
            height: 1,
            stride: 16,
            sequence: 1,
            captured_at: Instant::now(),
            dropped_frames: 0,
        })
        .unwrap();
        assert_eq!(
            image.into_raw(),
            vec![1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255]
        );
    }
}
