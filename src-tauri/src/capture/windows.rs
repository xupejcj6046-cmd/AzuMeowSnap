//! Windows capture backend — WGC via windows-capture for video frames and
//! WASAPI via cpal for system audio (loopback) + microphone.

use std::sync::mpsc;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use image::ImageEncoder;
use windows_capture::capture::{CaptureControl, Context, GraphicsCaptureApiHandler};
use windows_capture::frame::Frame;
use windows_capture::graphics_capture_api::{GraphicsCaptureApi, InternalCaptureControl};
use windows_capture::monitor::Monitor;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
    MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
};

use crate::core::geometry::Rect;
use crate::record::{AudioChunkSender, AudioQueueSendError, AudioSampleFormat, AudioSpec};

use super::{
    logical_monitor_frame, unique_display_identity_index, CaptureHealth, CapturedDisplay,
    DisplayIdentity, PlatformRecorder,
};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

// ---------------------------------------------------------------------------
// Frozen display capture (xcap / GDI)
// ---------------------------------------------------------------------------

const FROZEN_NATIVE_FRAME_TIMEOUT: Duration = Duration::from_secs(8);
/// 這次開啟後還沒拿到過畫面時多等一點：Windows 剛開機、剛喚醒或很忙時，
/// 第一張畫面可能要十幾秒，不要讓使用者第一次按就失敗。
const FROZEN_FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(30);
/// 時間到了再多給一點寬限：整個程式被系統卡住時，等待的一方和截圖的一方會同時醒來，
/// 畫面往往只晚幾毫秒到（12/25 實測：卡 19 秒，畫面比判定逾時晚 2 毫秒）。
const FROZEN_LATE_FRAME_GRACE: Duration = Duration::from_secs(2);
const FROZEN_POSTPROCESS_SLOW_WARNING: Duration = Duration::from_secs(30);
static FROZEN_CAPTURE_WORKER_ACTIVE: AtomicBool = AtomicBool::new(false);
static FROZEN_CAPTURE_HAS_FRAME: AtomicBool = AtomicBool::new(false);

fn frozen_native_frame_timeout(has_frame_before: bool) -> Duration {
    if has_frame_before {
        FROZEN_NATIVE_FRAME_TIMEOUT
    } else {
        FROZEN_FIRST_FRAME_TIMEOUT
    }
}

enum FrozenCaptureMessage<T> {
    NativeFrameReady,
    Finished(Result<T>),
}

struct FrozenCaptureWorkerPermit;

impl Drop for FrozenCaptureWorkerPermit {
    fn drop(&mut self) {
        FROZEN_CAPTURE_WORKER_ACTIVE.store(false, Ordering::Release);
    }
}

pub fn capture_active_display() -> Result<CapturedDisplay> {
    if FROZEN_CAPTURE_WORKER_ACTIVE
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        bail!(
            "A previous Windows screen capture is still waiting for the operating system. Restart Kiri if capture remains unavailable."
        );
    }

    let (sender, receiver) = mpsc::channel();
    let worker = std::thread::Builder::new()
        .name("kiri-frozen-capture".into())
        .spawn(move || {
            let result = {
                let _permit = FrozenCaptureWorkerPermit;
                capture_active_display_inner(&sender)
            };
            if sender.send(FrozenCaptureMessage::Finished(result)).is_err() {
                log::warn!("Windows frozen capture finished after its caller stopped waiting");
            }
        });
    if let Err(error) = worker {
        FROZEN_CAPTURE_WORKER_ACTIVE.store(false, Ordering::Release);
        return Err(anyhow!(
            "Could not start the Windows capture worker: {error}"
        ));
    }

    let result = receive_frozen_capture(
        receiver,
        frozen_native_frame_timeout(FROZEN_CAPTURE_HAS_FRAME.load(Ordering::Acquire)),
        FROZEN_POSTPROCESS_SLOW_WARNING,
        FROZEN_LATE_FRAME_GRACE,
    );
    if result.is_ok() {
        FROZEN_CAPTURE_HAS_FRAME.store(true, Ordering::Release);
    }
    result
}

fn receive_frozen_capture<T>(
    receiver: mpsc::Receiver<FrozenCaptureMessage<T>>,
    native_frame_timeout: Duration,
    postprocess_slow_warning: Duration,
    late_frame_grace: Duration,
) -> Result<T> {
    let first = match receiver.recv_timeout(native_frame_timeout) {
        Err(mpsc::RecvTimeoutError::Timeout) => {
            let late = receiver.recv_timeout(late_frame_grace);
            if late.is_ok() {
                log::warn!(
                    "Windows frozen capture: the first frame arrived after the {}-second limit; using it",
                    native_frame_timeout.as_secs()
                );
            }
            late
        }
        other => other,
    };
    match first {
        Ok(FrozenCaptureMessage::Finished(result)) => return result,
        Ok(FrozenCaptureMessage::NativeFrameReady) => {}
        Err(mpsc::RecvTimeoutError::Timeout) => bail!(
            "Windows screen capture did not return a frame within {} seconds. Restart Kiri if capture remains unavailable.",
            native_frame_timeout.as_secs()
        ),
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            bail!("The Windows screen capture worker stopped unexpectedly.")
        }
    }

    match receiver.recv_timeout(postprocess_slow_warning) {
        Ok(FrozenCaptureMessage::Finished(result)) => result,
        Ok(FrozenCaptureMessage::NativeFrameReady) => {
            bail!("The Windows screen capture worker reported its first frame more than once.")
        }
        Err(mpsc::RecvTimeoutError::Timeout) => {
            log::warn!(
                "Windows frozen capture: post-processing is still running after {} seconds; waiting for completion",
                postprocess_slow_warning.as_secs()
            );
            match receiver.recv() {
                Ok(FrozenCaptureMessage::Finished(result)) => result,
                Ok(FrozenCaptureMessage::NativeFrameReady) => bail!(
                    "The Windows screen capture worker reported its first frame more than once."
                ),
                Err(_) => bail!("The Windows screen capture worker stopped unexpectedly."),
            }
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            bail!("The Windows screen capture worker stopped unexpectedly.")
        }
    }
}

fn capture_active_display_inner(
    progress: &mpsc::Sender<FrozenCaptureMessage<CapturedDisplay>>,
) -> Result<CapturedDisplay> {
    let worker_started = Instant::now();
    log::info!("Windows frozen capture: worker started");
    let (cursor_x, cursor_y) = cursor_position()?;
    let monitor_enumeration_started = Instant::now();
    let monitors = xcap::Monitor::all()?;
    log::info!(
        "Windows frozen capture: enumerated {} monitor(s) in {} ms",
        monitors.len(),
        monitor_enumeration_started.elapsed().as_millis()
    );
    let monitor = monitors
        .iter()
        .find(|monitor| {
            let (Ok(mx), Ok(my), Ok(mw), Ok(mh)) =
                (monitor.x(), monitor.y(), monitor.width(), monitor.height())
            else {
                return false;
            };
            cursor_x >= mx
                && cursor_x < mx + mw as i32
                && cursor_y >= my
                && cursor_y < my + mh as i32
        })
        .or_else(|| monitors.first())
        .ok_or_else(|| anyhow!("The active display could not be captured."))?;

    log::info!("Windows frozen capture: requesting desktop frame through GDI");
    let frame_started = Instant::now();
    let image = monitor.capture_image()?;
    // 截圖含游標：緊接著畫面之後問游標，兩邊才對得上（先前那次只用來挑螢幕）
    let cursor_started = Instant::now();
    let with_cursor = image_with_cursor(&image, monitor.x()?, monitor.y()?);
    log::info!(
        "Windows frozen capture: cursor layer {} in {} ms",
        if with_cursor.is_some() { "drawn" } else { "absent" },
        cursor_started.elapsed().as_millis()
    );
    log::info!(
        "Windows frozen capture: GDI desktop frame received in {} ms ({} ms total)",
        frame_started.elapsed().as_millis(),
        worker_started.elapsed().as_millis()
    );
    progress
        .send(FrozenCaptureMessage::NativeFrameReady)
        .map_err(|_| anyhow!("The Windows screen capture caller stopped waiting."))?;

    let metadata_started = Instant::now();
    let scale = monitor.scale_factor().unwrap_or(1.0).max(1.0) as f64;
    let monitor_x = monitor.x()?;
    let monitor_y = monitor.y()?;
    let width = monitor.width()? as i64;
    let height = monitor.height()? as i64;
    let display_identity = DisplayIdentity {
        device_name: monitor.name()?,
        physical_x: monitor_x,
        physical_y: monitor_y,
        physical_width: u32::try_from(width).map_err(|_| anyhow!("Invalid display width."))?,
        physical_height: u32::try_from(height).map_err(|_| anyhow!("Invalid display height."))?,
        scale_factor: scale,
    };
    log::info!(
        "Windows frozen capture: display metadata resolved in {} ms",
        metadata_started.elapsed().as_millis()
    );

    let png_started = Instant::now();
    // 有游標的那份同時編，不多等
    let (png_bytes, cursor_png) = std::thread::scope(|scope| {
        let cursor = with_cursor
            .as_ref()
            .map(|image| scope.spawn(move || encode_frozen_capture_png(image)));
        let plain = encode_frozen_capture_png(&image);
        let cursor = cursor.and_then(|job| job.join().ok()).and_then(Result::ok);
        plain.map(|plain| (plain, cursor))
    })?;
    log::info!(
        "Windows frozen capture: PNG encoded in {} ms ({} bytes, cursor copy {})",
        png_started.elapsed().as_millis(),
        png_bytes.len(),
        cursor_png.as_ref().map_or(0, Vec::len)
    );

    // Enumerate visible windows of other processes, clipped to the monitor,
    // in display-local top-left points. EnumWindows already returns them in
    // front-to-back order, which is also the overlay's hit-test order.
    let window_enumeration_started = Instant::now();
    let window_rects =
        collect_frozen_window_rects(monitor_x, monitor_y, width as u32, height as u32, scale);
    log::info!(
        "Windows frozen capture: collected {} window candidate(s) in {} ms",
        window_rects.len(),
        window_enumeration_started.elapsed().as_millis()
    );

    let display_index_started = Instant::now();
    let display_id = monitor_index(monitor)?;
    log::info!(
        "Windows frozen capture: display index resolved in {} ms",
        display_index_started.elapsed().as_millis()
    );
    let captured = CapturedDisplay {
        png_data: png_bytes.into(),
        cursor_png_data: cursor_png.map(Into::into),
        pixel_width: width,
        pixel_height: height,
        screen_frame: logical_monitor_frame(
            monitor_x,
            monitor_y,
            width as u32,
            height as u32,
            scale,
        ),
        window_rects,
        display_id,
        display_identity: Some(display_identity),
        backing_scale: scale,
    };
    log::info!(
        "Windows frozen capture: worker completed in {} ms",
        worker_started.elapsed().as_millis()
    );
    Ok(captured)
}

fn cursor_position() -> Result<(i32, i32)> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut point = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut point) }.map_err(|e| anyhow!("GetCursorPos failed: {e}"))?;
    Ok((point.x, point.y))
}

/// The cursor bitmap is drawn by Windows itself, so this many pixels per side
/// is generous even for the largest accessibility pointer size.
const MAX_CURSOR_SIDE: i32 = 512;

/// Where the cursor lands on the monitor image: `(left, top, width, height)` of
/// the visible part, plus where the cursor's own top-left corner sits relative
/// to that part. `None` when no pixel of it is on this monitor.
pub(crate) fn cursor_patch(
    cursor: (i32, i32),
    hotspot: (i32, i32),
    size: (i32, i32),
    monitor_origin: (i32, i32),
    image_size: (u32, u32),
) -> Option<((u32, u32, u32, u32), (i32, i32))> {
    if size.0 <= 0 || size.1 <= 0 || size.0 > MAX_CURSOR_SIDE || size.1 > MAX_CURSOR_SIDE {
        return None;
    }
    let left = cursor.0 - hotspot.0 - monitor_origin.0;
    let top = cursor.1 - hotspot.1 - monitor_origin.1;
    let (image_width, image_height) = (i32::try_from(image_size.0).ok()?, i32::try_from(image_size.1).ok()?);
    let visible_left = left.max(0);
    let visible_top = top.max(0);
    let visible_right = (left + size.0).min(image_width);
    let visible_bottom = (top + size.1).min(image_height);
    if visible_right <= visible_left || visible_bottom <= visible_top {
        return None;
    }
    Some((
        (
            visible_left as u32,
            visible_top as u32,
            (visible_right - visible_left) as u32,
            (visible_bottom - visible_top) as u32,
        ),
        (left - visible_left, top - visible_top),
    ))
}

/// A copy of `image` with the current cursor drawn on it, or `None` when the
/// cursor is hidden, off this monitor or cannot be read. Windows draws it onto
/// the captured pixels (DrawIconEx), so the inverting I-beam comes out right.
/// Never fails the capture: any error just means no cursor.
pub(crate) fn image_with_cursor(image: &image::RgbaImage, monitor_x: i32, monitor_y: i32) -> Option<image::RgbaImage> {
    use windows::Win32::Graphics::Gdi::{
        BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
        DeleteDC, DeleteObject, GdiFlush, GetObjectW, HBITMAP, HGDIOBJ, SelectObject,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CURSOR_SHOWING, CURSORINFO, DI_NORMAL, DrawIconEx, GetCursorInfo, GetIconInfo, HICON, ICONINFO,
    };

    /// GetIconInfo hands out two bitmaps that the caller must delete.
    struct OwnedBitmaps([HBITMAP; 2]);
    impl Drop for OwnedBitmaps {
        fn drop(&mut self) {
            for bitmap in self.0 {
                if !bitmap.is_invalid() {
                    unsafe { _ = DeleteObject(HGDIOBJ(bitmap.0)) };
                }
            }
        }
    }
    fn bitmap_size(bitmap: HBITMAP) -> Option<(i32, i32)> {
        if bitmap.is_invalid() {
            return None;
        }
        let mut info = BITMAP::default();
        let read = unsafe {
            GetObjectW(HGDIOBJ(bitmap.0), size_of::<BITMAP>() as i32, Some((&mut info as *mut BITMAP).cast()))
        };
        (read > 0).then_some((info.bmWidth, info.bmHeight))
    }

    let mut cursor = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
    unsafe { GetCursorInfo(&mut cursor) }.ok()?;
    if cursor.flags.0 & CURSOR_SHOWING.0 == 0 || cursor.hCursor.is_invalid() {
        return None;
    }
    let icon = HICON(cursor.hCursor.0);
    let mut icon_info = ICONINFO::default();
    unsafe { GetIconInfo(icon, &mut icon_info) }.ok()?;
    let bitmaps = OwnedBitmaps([icon_info.hbmColor, icon_info.hbmMask]);
    // A monochrome cursor has no color bitmap; its mask is the AND and XOR
    // halves stacked, so it is twice as tall as the cursor.
    let size = bitmap_size(bitmaps.0[0])
        .or_else(|| bitmap_size(bitmaps.0[1]).map(|(width, height)| (width, height / 2)))?;
    let ((left, top, width, height), (offset_x, offset_y)) = cursor_patch(
        (cursor.ptScreenPos.x, cursor.ptScreenPos.y),
        (icon_info.xHotspot as i32, icon_info.yHotspot as i32),
        size,
        (monitor_x, monitor_y),
        image.dimensions(),
    )?;

    let dc = unsafe { CreateCompatibleDC(None) };
    if dc.is_invalid() {
        return None;
    }
    let header = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width as i32,
        // Negative: rows top to bottom, like the image
        biHeight: -(height as i32),
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    };
    let info = BITMAPINFO { bmiHeader: header, ..Default::default() };
    let mut bits = std::ptr::null_mut();
    let result = (|| {
        let dib = unsafe { CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) }.ok()?;
        let previous = unsafe { SelectObject(dc, HGDIOBJ(dib.0)) };
        let pixels = unsafe { std::slice::from_raw_parts_mut(bits.cast::<u8>(), (width * height * 4) as usize) };
        for row in 0..height {
            for column in 0..width {
                let [r, g, b, _] = image.get_pixel(left + column, top + row).0;
                let at = ((row * width + column) * 4) as usize;
                pixels[at..at + 4].copy_from_slice(&[b, g, r, 255]);
            }
        }
        let drawn = unsafe { DrawIconEx(dc, offset_x, offset_y, icon, size.0, size.1, 0, None, DI_NORMAL) };
        unsafe { _ = GdiFlush() };
        let mut out = drawn.ok().map(|()| image.clone());
        if let Some(out) = out.as_mut() {
            for row in 0..height {
                for column in 0..width {
                    let at = ((row * width + column) * 4) as usize;
                    let [b, g, r] = [pixels[at], pixels[at + 1], pixels[at + 2]];
                    let alpha = out.get_pixel(left + column, top + row).0[3];
                    out.put_pixel(left + column, top + row, image::Rgba([r, g, b, alpha]));
                }
            }
        }
        unsafe {
            SelectObject(dc, previous);
            _ = DeleteObject(HGDIOBJ(dib.0));
        }
        out
    })();
    unsafe { _ = DeleteDC(dc) };
    drop(bitmaps);
    result
}

/// 接手 ShareX（Alt+Print Screen）：the front window, cut out of the screen it
/// is on, with no selection screen.
pub(crate) struct WindowShot {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub title: Option<String>,
    /// Physical centre of the window, to show the saved card on its screen.
    pub center: (i32, i32),
}

/// The physical part of `window` that lies on the monitor at `monitor`
/// (left, top, width, height), relative to that monitor's top-left corner.
pub(crate) fn window_crop_on_monitor(
    window: (i32, i32, i32, i32),
    monitor: (i32, i32, u32, u32),
) -> Option<(u32, u32, u32, u32)> {
    let (left, top, right, bottom) = window;
    let (mx, my, mw, mh) = monitor;
    let (mright, mbottom) = (mx.saturating_add(mw as i32), my.saturating_add(mh as i32));
    let (l, t) = (left.max(mx), top.max(my));
    let (r, b) = (right.min(mright), bottom.min(mbottom));
    (r - l >= 2 && b - t >= 2).then(|| ((l - mx) as u32, (t - my) as u32, (r - l) as u32, (b - t) as u32))
}

/// `Ok(None)`: no window to capture (none in front, or it is minimized).
pub(crate) fn capture_foreground_window() -> Result<Option<WindowShot>> {
    use std::ffi::c_void;
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsIconic, IsWindowVisible};

    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() || !unsafe { IsWindowVisible(hwnd) }.as_bool() || unsafe { IsIconic(hwnd) }.as_bool() {
        return Ok(None);
    }
    // The visible frame, without the invisible resize border Windows adds.
    let mut bounds = RECT::default();
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut bounds as *mut RECT as *mut c_void,
            std::mem::size_of::<RECT>() as u32,
        )
    }
    .map_err(|error| anyhow!("The window size could not be read: {error}"))?;
    let title = crate::platform::frontmost_application().and_then(|(_, name)| name);
    let center = ((bounds.left + bounds.right) / 2, (bounds.top + bounds.bottom) / 2);
    let monitors = xcap::Monitor::all()?;
    let on = |monitor: &&xcap::Monitor| {
        let (Ok(mx), Ok(my), Ok(mw), Ok(mh)) = (monitor.x(), monitor.y(), monitor.width(), monitor.height()) else {
            return false;
        };
        center.0 >= mx && center.0 < mx + mw as i32 && center.1 >= my && center.1 < my + mh as i32
    };
    let Some(monitor) = monitors.iter().find(on).or_else(|| monitors.first()) else {
        bail!("The screen could not be captured.");
    };
    let Some((x, y, width, height)) = window_crop_on_monitor(
        (bounds.left, bounds.top, bounds.right, bounds.bottom),
        (monitor.x()?, monitor.y()?, monitor.width()?, monitor.height()?),
    ) else {
        return Ok(None);
    };
    let image = monitor.capture_image()?;
    if x + width > image.width() || y + height > image.height() {
        bail!("The screen changed while the window was captured.");
    }
    let cropped = image::imageops::crop_imm(&image, x, y, width, height).to_image();
    let png = encode_frozen_capture_png(&cropped)?;
    Ok(Some(WindowShot { png, width, height, title, center }))
}

fn encode_frozen_capture_png(image: &image::RgbaImage) -> Result<Vec<u8>> {
    let mut png_bytes = Vec::new();
    image::codecs::png::PngEncoder::new_with_quality(
        &mut png_bytes,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Sub,
    )
    .write_image(
        image.as_raw(),
        image.width(),
        image.height(),
        image::ExtendedColorType::Rgba8,
    )?;
    Ok(png_bytes)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PhysicalWindowBounds {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

fn clipped_logical_window_rect(
    window: PhysicalWindowBounds,
    monitor_x: i32,
    monitor_y: i32,
    monitor_width: u32,
    monitor_height: u32,
    scale: f64,
) -> Option<Rect> {
    let scale = scale.max(1.0);
    let monitor_left = f64::from(monitor_x);
    let monitor_top = f64::from(monitor_y);
    let monitor_right = monitor_left + f64::from(monitor_width);
    let monitor_bottom = monitor_top + f64::from(monitor_height);
    let clipped_left = f64::from(window.left).max(monitor_left);
    let clipped_top = f64::from(window.top).max(monitor_top);
    let clipped_right = f64::from(window.right).min(monitor_right);
    let clipped_bottom = f64::from(window.bottom).min(monitor_bottom);
    let logical_width = (clipped_right - clipped_left) / scale;
    let logical_height = (clipped_bottom - clipped_top) / scale;
    if logical_width < 8.0 || logical_height < 8.0 {
        return None;
    }
    Some(Rect::new(
        (clipped_left - monitor_left) / scale,
        (clipped_top - monitor_top) / scale,
        logical_width,
        logical_height,
    ))
}

fn collect_frozen_window_rects(
    monitor_x: i32,
    monitor_y: i32,
    monitor_width: u32,
    monitor_height: u32,
    scale: f64,
) -> Vec<Rect> {
    use std::ffi::c_void;
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows::Win32::Graphics::Dwm::{
        DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetShellWindow, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    };

    struct EnumerationContext {
        own_pid: u32,
        shell_window: HWND,
        monitor_x: i32,
        monitor_y: i32,
        monitor_width: u32,
        monitor_height: u32,
        scale: f64,
        rects: Vec<Rect>,
    }

    extern "system" fn collect_window(hwnd: HWND, state: LPARAM) -> BOOL {
        let context = unsafe { &mut *(state.0 as *mut EnumerationContext) };
        let mut pid = 0_u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid == 0 || pid == context.own_pid || hwnd == context.shell_window {
            return BOOL(1);
        }
        if !unsafe { IsWindowVisible(hwnd) }.as_bool() || unsafe { IsIconic(hwnd) }.as_bool() {
            return BOOL(1);
        }

        let mut cloaked = 0_u32;
        let cloak_query = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                &mut cloaked as *mut u32 as *mut c_void,
                std::mem::size_of::<u32>() as u32,
            )
        };
        if cloak_query.is_ok() && cloaked != 0 {
            return BOOL(1);
        }

        let mut bounds = RECT::default();
        if unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                &mut bounds as *mut RECT as *mut c_void,
                std::mem::size_of::<RECT>() as u32,
            )
        }
        .is_err()
        {
            return BOOL(1);
        }

        if let Some(rect) = clipped_logical_window_rect(
            PhysicalWindowBounds {
                left: bounds.left,
                top: bounds.top,
                right: bounds.right,
                bottom: bounds.bottom,
            },
            context.monitor_x,
            context.monitor_y,
            context.monitor_width,
            context.monitor_height,
            context.scale,
        ) {
            context.rects.push(rect);
        }
        BOOL(1)
    }

    let mut context = EnumerationContext {
        own_pid: std::process::id(),
        shell_window: unsafe { GetShellWindow() },
        monitor_x,
        monitor_y,
        monitor_width,
        monitor_height,
        scale,
        rects: Vec::new(),
    };
    let result = unsafe {
        EnumWindows(
            Some(collect_window),
            LPARAM(&mut context as *mut EnumerationContext as isize),
        )
    };
    if let Err(error) = result {
        // Window snapping is best-effort; never discard a valid frozen frame
        // because the desktop changed while its windows were enumerated.
        log::warn!("Windows frozen capture: window enumeration failed: {error}");
    }
    context.rects
}

fn monitor_index(monitor: &xcap::Monitor) -> Result<u32> {
    // Both crates follow EnumDisplayMonitors ordering, but xcap exposes the
    // zero-based Vec position while windows-capture requires a one-based
    // index. Store the one-based value in CapturedDisplay so recording cannot
    // accidentally select the preceding monitor (or reject the primary one).
    let monitors = xcap::Monitor::all()?;
    let target_id = monitor.id().map_err(|e| anyhow!("{e}"))?;
    monitors
        .iter()
        .position(|m| m.id().map(|id| id == target_id).unwrap_or(false))
        .map(windows_capture_monitor_index)
        .transpose()?
        .ok_or_else(|| anyhow!("display unavailable"))
}

fn windows_capture_monitor_index(xcap_position: usize) -> Result<u32> {
    let one_based = xcap_position
        .checked_add(1)
        .ok_or_else(|| anyhow!("The display index is too large."))?;
    u32::try_from(one_based).map_err(|_| anyhow!("The display index is too large."))
}

pub(crate) fn current_display_identities() -> Result<Vec<DisplayIdentity>> {
    xcap::Monitor::all()?.iter().map(xcap_display_identity).collect()
}

fn xcap_display_identity(monitor: &xcap::Monitor) -> Result<DisplayIdentity> {
    Ok(DisplayIdentity {
        device_name: monitor.name()?,
        physical_x: monitor.x()?,
        physical_y: monitor.y()?,
        physical_width: monitor.width()?,
        physical_height: monitor.height()?,
        scale_factor: monitor.scale_factor()?.max(1.0) as f64,
    })
}

/// 重截上次的區域：截 `expected` 那個螢幕上的一塊（像素，從螢幕左上角算）。
/// 螢幕要還在、大小縮放都沒變，那一塊也要整個在螢幕裡，不然回錯誤。
pub(crate) fn capture_display_area(
    expected: &DisplayIdentity,
    (x, y, width, height): (u32, u32, u32, u32),
) -> Result<Vec<u8>> {
    let monitors = xcap::Monitor::all()?;
    let identities = monitors.iter().map(xcap_display_identity).collect::<Result<Vec<_>>>()?;
    let index = unique_display_identity_index(expected, &identities)
        .ok_or_else(|| anyhow!("The display changed or is no longer uniquely available."))?;
    let image = monitors[index].capture_image()?;
    let fits = width >= 2
        && height >= 2
        && x.checked_add(width).is_some_and(|right| right <= image.width())
        && y.checked_add(height).is_some_and(|bottom| bottom <= image.height());
    if !fits {
        bail!("The area is outside the screen.");
    }
    let cropped = image::imageops::crop_imm(&image, x, y, width, height).to_image();
    encode_frozen_capture_png(&cropped)
}

fn resolve_recording_monitor(expected: &DisplayIdentity) -> Result<Monitor> {
    let current = current_display_identities()?;
    unique_display_identity_index(expected, &current).ok_or_else(|| {
        anyhow!("The selected display changed or is no longer uniquely available. Select it again.")
    })?;

    let mut matches = Monitor::enumerate()?.into_iter().filter_map(|monitor| {
        monitor
            .device_name()
            .ok()
            .filter(|name| name == &expected.device_name)
            .map(|_| monitor)
    });
    let selected = matches
        .next()
        .ok_or_else(|| anyhow!("The selected display is no longer available. Select it again."))?;
    if matches.next().is_some() {
        bail!("The selected display is ambiguous. Select it again.");
    }
    Ok(selected)
}

// ---------------------------------------------------------------------------
// Recording (WGC frames + WASAPI audio)
// ---------------------------------------------------------------------------

struct WinHandlerState {
    video_tx: Option<super::VideoFrameSender>,
    region_px: PixelRegion,
    dropped_frames: u64,
    capture_health: Arc<CaptureHealth>,
    paused: Arc<std::sync::atomic::AtomicBool>,
}

#[derive(Clone, Copy)]
struct PixelRegion {
    x: usize,
    y: usize,
    width: usize,
    height: usize,
}

struct WinCaptureHandler {
    slot: Arc<Mutex<WinHandlerState>>,
}

impl GraphicsCaptureApiHandler for WinCaptureHandler {
    type Flags = Arc<Mutex<WinHandlerState>>;
    type Error = Box<dyn std::error::Error + Send + Sync>;

    fn new(ctx: Context<Self::Flags>) -> std::result::Result<Self, Self::Error> {
        Ok(Self { slot: ctx.flags })
    }

    fn on_frame_arrived(
        &mut self,
        frame: &mut Frame,
        _capture_control: InternalCaptureControl,
    ) -> std::result::Result<(), Self::Error> {
        let mut state = self.slot.lock().unwrap();
        if state.paused.load(std::sync::atomic::Ordering::Acquire) {
            return Ok(());
        }
        let Some(tx) = state.video_tx.as_ref() else {
            return Ok(());
        };
        let width = frame.width() as usize;
        let height = frame.height() as usize;
        let mut frame_buffer = frame.buffer()?;
        let row_pitch = frame_buffer.row_pitch() as usize;
        let out = crop_rgba_to_bgra(
            frame_buffer.as_raw_buffer(),
            width,
            height,
            row_pitch,
            state.region_px,
        );
        drop(frame_buffer);
        if let Err(mpsc::TrySendError::Full(_)) = tx.try_send(out) {
            state.dropped_frames += 1;
            if state.dropped_frames == 1 || state.dropped_frames.is_multiple_of(30) {
                log::warn!(
                    "WindowsRecorder: encoder backpressure dropped {} frames",
                    state.dropped_frames
                );
            }
        }
        Ok(())
    }

    fn on_closed(&mut self) -> std::result::Result<(), Self::Error> {
        let health = Arc::clone(&self.slot.lock().unwrap().capture_health);
        if health.report_unexpected_stop("Windows Graphics Capture closed the session.".into()) {
            log::error!("WindowsRecorder: graphics capture closed unexpectedly");
        }
        Ok(())
    }
}

fn crop_rgba_to_bgra(
    raw: &[u8],
    frame_width: usize,
    frame_height: usize,
    row_pitch: usize,
    region: PixelRegion,
) -> Vec<u8> {
    // Always return one complete encoder frame. A display-size transition or
    // an edge-rounding pixel must not shift every subsequent rawvideo frame.
    let Some(output_len) = region
        .width
        .checked_mul(region.height)
        .and_then(|pixels| pixels.checked_mul(4))
    else {
        return Vec::new();
    };
    let mut out = vec![0; output_len];
    let Some(source_x) = region.x.checked_mul(4) else {
        return out;
    };
    let Some(logical_row_bytes) = frame_width.checked_mul(4) else {
        return out;
    };
    if region.x >= frame_width || region.y >= frame_height || row_pitch == 0 {
        return out;
    }

    let copy_width = region.width.min(frame_width - region.x);
    let copy_height = region.height.min(frame_height - region.y);
    for row in 0..copy_height {
        let Some(source_row) = (region.y + row).checked_mul(row_pitch) else {
            break;
        };
        let Some(source_start) = source_row.checked_add(source_x) else {
            break;
        };
        let source_end = source_row
            .saturating_add(logical_row_bytes.min(row_pitch))
            .min(raw.len());
        if source_start >= source_end {
            continue;
        }
        let available_pixels = (source_end - source_start) / 4;
        let row_pixels = copy_width.min(available_pixels);
        let destination_start = row * region.width * 4;
        let source = &raw[source_start..source_start + row_pixels * 4];
        let destination = &mut out[destination_start..destination_start + row_pixels * 4];
        for (rgba, bgra) in source.chunks_exact(4).zip(destination.chunks_exact_mut(4)) {
            bgra.copy_from_slice(&[rgba[2], rgba[1], rgba[0], rgba[3]]);
        }
    }
    out
}

fn recording_draw_border_settings() -> DrawBorderSettings {
    use windows::Graphics::Capture::{GraphicsCaptureAccess, GraphicsCaptureAccessKind};
    use windows::Security::Authorization::AppCapabilityAccess::AppCapabilityAccessStatus;
    use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};

    // This runs on the recorder startup worker, before either audio or video
    // capture. Balance even S_FALSE: the worker may already have a WinRT apartment.
    if let Err(error) = unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
        log::warn!("WindowsRecorder: capture-border WinRT initialization unavailable: {error}");
        return DrawBorderSettings::Default;
    }
    struct WinRtGuard;
    impl Drop for WinRtGuard {
        fn drop(&mut self) {
            unsafe { RoUninitialize() };
        }
    }
    let _winrt = WinRtGuard;

    recording_draw_border_settings_with(
        || Ok(GraphicsCaptureApi::is_border_settings_supported()?),
        || {
            // Without this request Windows may accept IsBorderRequired(false)
            // but still draw its monitor-wide yellow border. windows-capture only
            // sets the property; it does not request the required access.
            let access =
                GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless)?
                    .join()?;
            log::info!(
                "WindowsRecorder: borderless capture access status={}",
                access.0
            );
            Ok(access == AppCapabilityAccessStatus::Allowed)
        },
    )
}

fn recording_draw_border_settings_with(
    is_supported: impl FnOnce() -> Result<bool>,
    request_access: impl FnOnce() -> Result<bool>,
) -> DrawBorderSettings {
    // The property and permission API are optional on older supported Windows.
    // Never request access there, or make permission denial an encoding failure.
    let access = is_supported().and_then(|supported| {
        if supported {
            request_access()
        } else {
            Ok(false)
        }
    });
    match access {
        Ok(true) => DrawBorderSettings::WithoutBorder,
        Ok(false) => DrawBorderSettings::Default,
        Err(error) => {
            log::warn!("WindowsRecorder: keeping the system capture border: {error}");
            DrawBorderSettings::Default
        }
    }
}

fn recording_minimum_update_interval() -> MinimumUpdateIntervalSettings {
    match GraphicsCaptureApi::is_minimum_update_interval_supported() {
        Ok(true) => MinimumUpdateIntervalSettings::Custom(std::time::Duration::from_secs_f64(
            1.0 / f64::from(crate::core::policy::RecordingPolicy::FRAMES_PER_SECOND),
        )),
        Ok(false) => MinimumUpdateIntervalSettings::Default,
        Err(error) => {
            log::warn!(
                "WindowsRecorder: could not query capture frame-rate throttling support: {error}"
            );
            MinimumUpdateIntervalSettings::Default
        }
    }
}

pub struct WindowsRecorder {
    control: Option<CaptureControl<WinCaptureHandler, Box<dyn std::error::Error + Send + Sync>>>,
    _audio_streams: Vec<cpal::Stream>,
    system_audio_spec: Option<AudioSpec>,
    microphone_spec: Option<AudioSpec>,
    capture_health: Arc<CaptureHealth>,
    paused: Arc<std::sync::atomic::AtomicBool>,
}

impl WindowsRecorder {
    pub fn start(
        display_identity: &DisplayIdentity,
        region: Rect,
        backing_scale: f64,
        options: crate::core::policy::RecordingOptions,
        video_tx: super::VideoFrameSender,
        audio_tx: Option<AudioChunkSender>,
        mic_tx: Option<AudioChunkSender>,
    ) -> Result<WindowsRecorder> {
        if region.width < 2.0 || region.height < 2.0 {
            bail!("The recording region is too small.");
        }
        let monitor = resolve_recording_monitor(display_identity)?;

        let region_px = PixelRegion {
            x: (region.x * backing_scale).round().max(0.0) as usize,
            y: (region.y * backing_scale).round().max(0.0) as usize,
            width: crate::core::policy::RecordingPolicy::pixel_dimension(
                region.width,
                backing_scale,
            ) as usize,
            height: crate::core::policy::RecordingPolicy::pixel_dimension(
                region.height,
                backing_scale,
            ) as usize,
        };

        let paused = Arc::new(std::sync::atomic::AtomicBool::new(false));

        let draw_border = recording_draw_border_settings();

        // Start audio capture (system loopback + microphone) when requested.
        let audio = start_audio(&options, audio_tx, mic_tx, Arc::clone(&paused))?;

        let cursor = if options.shows_cursor {
            CursorCaptureSettings::Default
        } else {
            CursorCaptureSettings::WithoutCursor
        };

        let capture_health = Arc::new(CaptureHealth::default());
        let state_slot = Arc::new(Mutex::new(WinHandlerState {
            video_tx: Some(video_tx),
            region_px,
            dropped_frames: 0,
            capture_health: Arc::clone(&capture_health),
            paused: Arc::clone(&paused),
        }));

        let settings = Settings::new(
            monitor,
            cursor,
            draw_border,
            SecondaryWindowSettings::Default,
            recording_minimum_update_interval(),
            DirtyRegionSettings::Default,
            ColorFormat::Rgba8,
            state_slot,
        );

        let control =
            WinCaptureHandler::start_free_threaded(settings).map_err(|e| anyhow!("{e}"))?;

        Ok(WindowsRecorder {
            control: Some(control),
            _audio_streams: audio.streams,
            system_audio_spec: audio.system_audio_spec,
            microphone_spec: audio.microphone_spec,
            capture_health,
            paused,
        })
    }

    pub fn system_audio_spec(&self) -> Option<AudioSpec> {
        self.system_audio_spec
    }

    pub fn microphone_spec(&self) -> Option<AudioSpec> {
        self.microphone_spec
    }
}

impl PlatformRecorder for WindowsRecorder {
    fn stop(&mut self) -> Result<()> {
        // `CaptureControl::stop` consumes itself, so take it out of the slot
        // and drop it after the capture thread has been joined.
        self.capture_health.begin_expected_stop();
        if let Some(control) = self.control.take() {
            control.stop().map_err(|e| anyhow!("{e}"))?;
        }
        if let Some(error) = self.capture_health.unexpected_failure() {
            bail!("Screen capture stopped unexpectedly: {error}");
        }
        Ok(())
    }

    fn pause(&mut self) -> Result<()> {
        self.paused
            .store(true, std::sync::atomic::Ordering::Release);
        Ok(())
    }

    fn resume(&mut self) -> Result<()> {
        self.paused
            .store(false, std::sync::atomic::Ordering::Release);
        Ok(())
    }
}

fn start_audio(
    options: &crate::core::policy::RecordingOptions,
    audio_tx: Option<AudioChunkSender>,
    mic_tx: Option<AudioChunkSender>,
    paused: Arc<std::sync::atomic::AtomicBool>,
) -> Result<StartedAudio> {
    let mut streams = Vec::new();
    let mut system_audio_spec = None;
    let mut microphone_spec = None;
    let host = cpal::default_host();

    if options.captures_system_audio {
        let tx = audio_tx.ok_or_else(|| anyhow!("The system-audio pipe is unavailable."))?;
        let device = host
            .default_output_device()
            .ok_or_else(|| anyhow!("No system-audio output device is available."))?;
        let (stream, spec) =
            build_audio_stream(&device, AudioDeviceKind::Loopback, tx, Arc::clone(&paused))?;
        streams.push(stream);
        system_audio_spec = Some(spec);
    }

    if options.captures_microphone {
        let tx = mic_tx.ok_or_else(|| anyhow!("The microphone pipe is unavailable."))?;
        let device = crate::microphone::devices::cpal_input_device(options.microphone_device_id.as_deref())?;
        let (stream, spec) = build_audio_stream(
            &device,
            AudioDeviceKind::Microphone,
            tx,
            Arc::clone(&paused),
        )?;
        streams.push(stream);
        microphone_spec = Some(spec);
    }

    Ok(StartedAudio {
        streams,
        system_audio_spec,
        microphone_spec,
    })
}

struct StartedAudio {
    streams: Vec<cpal::Stream>,
    system_audio_spec: Option<AudioSpec>,
    microphone_spec: Option<AudioSpec>,
}

#[derive(Clone, Copy)]
enum AudioDeviceKind {
    Loopback,
    Microphone,
}

fn build_audio_stream(
    device: &cpal::Device,
    kind: AudioDeviceKind,
    tx: AudioChunkSender,
    paused: Arc<std::sync::atomic::AtomicBool>,
) -> Result<(cpal::Stream, AudioSpec)> {
    let config = preferred_audio_config(device, kind)?;
    let format = match config.sample_format() {
        cpal::SampleFormat::F32 => AudioSampleFormat::F32,
        cpal::SampleFormat::I16 => AudioSampleFormat::I16,
        cpal::SampleFormat::U16 => AudioSampleFormat::U16,
        other => bail!("Unsupported audio sample format: {other}"),
    };
    let spec = AudioSpec {
        sample_rate: config.sample_rate(),
        channels: u32::from(config.channels()),
        format,
    };
    tx.configure(spec)?;
    let dropped_chunks = std::sync::atomic::AtomicU64::new(0);
    let error_tx = tx.clone();
    let stream = device
        .build_input_stream_raw(
            config.config(),
            config.sample_format(),
            move |data, _| {
                if paused.load(std::sync::atomic::Ordering::Acquire) {
                    return;
                }
                match tx.try_send(data.bytes().to_vec()) {
                    Ok(()) | Err(AudioQueueSendError::Closed) => {}
                    Err(
                        error @ (AudioQueueSendError::Unconfigured
                        | AudioQueueSendError::Overloaded),
                    ) => {
                        let dropped =
                            dropped_chunks.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                        if dropped == 1 || dropped.is_multiple_of(100) {
                            log::warn!(
                            "WindowsRecorder: audio queue rejected {dropped} chunks ({error:?})"
                        );
                        }
                    }
                }
            },
            move |error| {
                log::error!("WindowsRecorder: audio input stream failed: {error}");
                error_tx.report_capture_failure();
            },
            None,
        )
        .map_err(|error| anyhow!("Could not start the audio input stream: {error}"))?;
    stream
        .play()
        .map_err(|error| anyhow!("Could not activate the audio input stream: {error}"))?;
    Ok((stream, spec))
}

fn preferred_audio_config(
    device: &cpal::Device,
    kind: AudioDeviceKind,
) -> Result<cpal::SupportedStreamConfig> {
    let ranges = match kind {
        AudioDeviceKind::Loopback => device
            .supported_output_configs()
            .map(|configs| configs.collect::<Vec<_>>()),
        AudioDeviceKind::Microphone => device
            .supported_input_configs()
            .map(|configs| configs.collect::<Vec<_>>()),
    };
    let selected = ranges.ok().and_then(|ranges| {
        ranges
            .into_iter()
            .filter(|range| supported_sample_format(range.sample_format()))
            .map(|range| {
                let sample_rate = 48_000.clamp(range.min_sample_rate(), range.max_sample_rate());
                range.with_sample_rate(sample_rate)
            })
            .min_by_key(audio_config_rank)
    });
    if let Some(config) = selected {
        return Ok(config);
    }

    let fallback = match kind {
        AudioDeviceKind::Loopback => device.default_output_config(),
        AudioDeviceKind::Microphone => device.default_input_config(),
    }
    .map_err(|error| anyhow!("Could not query the audio device format: {error}"))?;
    if !supported_sample_format(fallback.sample_format()) {
        bail!(
            "Unsupported audio sample format: {}",
            fallback.sample_format()
        );
    }
    Ok(fallback)
}

fn supported_sample_format(format: cpal::SampleFormat) -> bool {
    matches!(
        format,
        cpal::SampleFormat::F32 | cpal::SampleFormat::I16 | cpal::SampleFormat::U16
    )
}

fn audio_config_rank(config: &cpal::SupportedStreamConfig) -> (u8, u8, u32) {
    let channels = match config.channels() {
        2 => 0,
        1 => 1,
        channels => 2u8.saturating_add(channels.min(u8::MAX as u16) as u8),
    };
    let format = match config.sample_format() {
        cpal::SampleFormat::F32 => 0,
        cpal::SampleFormat::I16 => 1,
        cpal::SampleFormat::U16 => 2,
        _ => u8::MAX,
    };
    (channels, format, config.sample_rate().abs_diff(48_000))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cursor_lands_at_its_hotspot_in_monitor_pixels() {
        // Second monitor at x = 1920; arrow 32 px with its tip (hotspot) at 0,0
        assert_eq!(
            cursor_patch((2020, 50), (0, 0), (32, 32), (1920, 0), (2560, 1440)),
            Some(((100, 50, 32, 32), (0, 0)))
        );
        // I-beam whose hotspot is its middle
        assert_eq!(
            cursor_patch((500, 300), (16, 16), (32, 32), (0, 0), (1920, 1080)),
            Some(((484, 284, 32, 32), (0, 0)))
        );
        // A monitor left of the main one has a negative origin
        assert_eq!(
            cursor_patch((-1000, 10), (0, 0), (32, 32), (-1920, 0), (1920, 1080)),
            Some(((920, 10, 32, 32), (0, 0)))
        );
    }

    #[test]
    fn a_cursor_at_the_edge_is_cut_and_one_off_screen_is_left_out() {
        // Half past the top-left corner: only the visible quarter is drawn,
        // and the cursor itself starts 16 px before that part.
        assert_eq!(
            cursor_patch((0, 0), (16, 16), (32, 32), (0, 0), (1920, 1080)),
            Some(((0, 0, 16, 16), (-16, -16)))
        );
        // Past the bottom-right corner
        assert_eq!(
            cursor_patch((1910, 1075), (0, 0), (32, 32), (0, 0), (1920, 1080)),
            Some(((1910, 1075, 10, 5), (0, 0)))
        );
        // On another monitor
        assert_eq!(cursor_patch((3000, 10), (0, 0), (32, 32), (0, 0), (1920, 1080)), None);
        // Nonsense sizes from a broken cursor
        assert_eq!(cursor_patch((10, 10), (0, 0), (0, 32), (0, 0), (1920, 1080)), None);
        assert_eq!(cursor_patch((10, 10), (0, 0), (513, 32), (0, 0), (1920, 1080)), None);
        assert_eq!(cursor_patch((10, 10), (0, 0), (512, 512), (0, 0), (1920, 1080)).map(|p| p.0), Some((10, 10, 512, 512)));
    }

    #[test]
    fn drawing_the_cursor_never_changes_the_plain_capture_or_its_size() {
        // Whether a cursor shows depends on the machine running the test; either
        // way the plain image stays as it was and a cursor copy has its size.
        let plain = image::RgbaImage::from_pixel(64, 48, image::Rgba([10, 20, 30, 255]));
        let before = plain.clone();
        if let Some(copy) = image_with_cursor(&plain, 0, 0) {
            assert_eq!(copy.dimensions(), plain.dimensions());
            assert!(copy.pixels().all(|pixel| pixel.0[3] == 255), "alpha is kept");
        }
        // Far away from every monitor: no cursor pixel lands on it
        assert!(image_with_cursor(&plain, -100_000, -100_000).is_none());
        assert_eq!(plain, before);
    }

    #[test]
    fn a_showing_cursor_is_really_drawn_where_it_is() {
        use windows::Win32::UI::WindowsAndMessaging::{CURSOR_SHOWING, CURSORINFO, GetCursorInfo};
        let mut info = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
        if unsafe { GetCursorInfo(&mut info) }.is_err() || info.flags.0 & CURSOR_SHOWING.0 == 0 {
            eprintln!("no visible cursor on this machine right now; drawing not checked");
            return;
        }
        // Pretend the monitor starts 100 px up-left of the cursor, so its hotspot lands at 100,100.
        let (x, y) = (info.ptScreenPos.x, info.ptScreenPos.y);
        for background in [[0, 0, 0, 255], [255, 255, 255, 255], [40, 120, 200, 255]] {
            let plain = image::RgbaImage::from_pixel(300, 300, image::Rgba(background));
            let copy = image_with_cursor(&plain, x - 100, y - 100).expect("a showing cursor is drawn");
            let changed: Vec<(u32, u32)> = copy
                .enumerate_pixels()
                .filter(|(_, _, pixel)| pixel.0 != background)
                .map(|(px, py, _)| (px, py))
                .collect();
            assert!(!changed.is_empty(), "the cursor left pixels on {background:?}");
            // Every drawn pixel is near the hotspot (within the 512 px cap, in practice far less)
            assert!(changed.iter().all(|&(px, py)| px + 64 >= 100 && py + 64 >= 100 && px < 100 + 256 && py < 100 + 256),
                "{:?}", changed.first());
        }
    }

    #[test]
    fn recording_border_skips_permission_on_older_windows() {
        let settings = recording_draw_border_settings_with(
            || Ok(false),
            || panic!("old Windows must not call the optional permission API"),
        );
        assert_eq!(settings, DrawBorderSettings::Default);
    }

    #[test]
    fn recording_border_skips_permission_when_support_query_fails() {
        let settings = recording_draw_border_settings_with(
            || Err(anyhow!("support query unavailable")),
            || panic!("an unavailable capability must not request permission"),
        );
        assert_eq!(settings, DrawBorderSettings::Default);
    }

    #[test]
    fn recording_border_is_disabled_only_after_access_is_granted() {
        assert_eq!(
            recording_draw_border_settings_with(|| Ok(true), || Ok(true)),
            DrawBorderSettings::WithoutBorder,
        );
        assert_eq!(
            recording_draw_border_settings_with(|| Ok(true), || Ok(false)),
            DrawBorderSettings::Default,
        );
    }

    #[test]
    fn recording_border_permission_failure_keeps_recording_available() {
        assert_eq!(
            recording_draw_border_settings_with(
                || Ok(true),
                || Err(anyhow!("borderless access unavailable")),
            ),
            DrawBorderSettings::Default,
        );
    }

    #[test]
    fn windows_capture_monitor_indices_are_one_based() {
        assert_eq!(windows_capture_monitor_index(0).unwrap(), 1);
        assert_eq!(windows_capture_monitor_index(1).unwrap(), 2);
    }

    #[test]
    fn windows_capture_monitor_index_rejects_overflow() {
        assert!(windows_capture_monitor_index(usize::MAX).is_err());
    }

    #[test]
    fn frozen_capture_fast_png_round_trips_rgba_pixels() {
        let pixels = vec![
            1, 2, 3, 4, 5, 6, 7, 8, // row 0
            9, 10, 11, 12, 13, 14, 15, 16, // row 1
        ];
        let image = image::RgbaImage::from_raw(2, 2, pixels.clone()).unwrap();

        let encoded = encode_frozen_capture_png(&image).unwrap();
        let decoded = image::load_from_memory_with_format(&encoded, image::ImageFormat::Png)
            .unwrap()
            .into_rgba8();

        assert_eq!(decoded.as_raw(), &pixels);
    }

    #[test]
    fn frozen_window_rect_is_clipped_and_scaled_into_monitor_coordinates() {
        let rect = clipped_logical_window_rect(
            PhysicalWindowBounds {
                left: -2_000,
                top: 40,
                right: -800,
                bottom: 800,
            },
            -1_920,
            100,
            1_920,
            1_080,
            2.0,
        )
        .unwrap();

        assert_eq!(rect, Rect::new(0.0, 0.0, 560.0, 350.0));
    }

    #[test]
    fn frozen_window_rect_rejects_offscreen_and_tiny_candidates() {
        assert!(clipped_logical_window_rect(
            PhysicalWindowBounds {
                left: -400,
                top: 10,
                right: -100,
                bottom: 200,
            },
            0,
            0,
            1_920,
            1_080,
            1.0,
        )
        .is_none());
        assert!(clipped_logical_window_rect(
            PhysicalWindowBounds {
                left: 100,
                top: 100,
                right: 110,
                bottom: 110,
            },
            0,
            0,
            1_920,
            1_080,
            2.0,
        )
        .is_none());
    }

    #[test]
    fn frozen_capture_wait_propagates_success() {
        let (sender, receiver) = mpsc::channel::<FrozenCaptureMessage<u8>>();
        sender.send(FrozenCaptureMessage::NativeFrameReady).unwrap();
        sender
            .send(FrozenCaptureMessage::Finished(Ok(42_u8)))
            .unwrap();
        assert_eq!(
            receive_frozen_capture(
                receiver,
                Duration::from_millis(10),
                Duration::from_millis(10),
                Duration::ZERO,
            )
            .unwrap(),
            42
        );
    }

    #[test]
    fn frozen_capture_wait_allows_slow_postprocessing_after_first_frame() {
        let (sender, receiver) = mpsc::channel::<FrozenCaptureMessage<u8>>();
        sender.send(FrozenCaptureMessage::NativeFrameReady).unwrap();
        let worker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            sender
                .send(FrozenCaptureMessage::Finished(Ok(42_u8)))
                .unwrap();
        });

        let value = receive_frozen_capture(
            receiver,
            Duration::from_millis(1),
            Duration::from_millis(500),
            Duration::ZERO,
        )
        .unwrap();
        worker.join().unwrap();
        assert_eq!(value, 42);
    }

    #[test]
    fn frozen_capture_wait_times_out_before_first_frame() {
        let (_sender, receiver) = mpsc::channel::<FrozenCaptureMessage<u8>>();
        let error = receive_frozen_capture(
            receiver,
            Duration::from_millis(1),
            Duration::from_millis(10),
            Duration::ZERO,
        )
        .unwrap_err();
        assert!(error.to_string().contains("did not return a frame"));
    }

    #[test]
    fn frozen_capture_wait_continues_after_a_slow_postprocessing_warning() {
        let (sender, receiver) = mpsc::channel();
        sender.send(FrozenCaptureMessage::NativeFrameReady).unwrap();
        let worker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            sender
                .send(FrozenCaptureMessage::Finished(Ok(42_u8)))
                .unwrap();
        });

        let value = receive_frozen_capture(
            receiver,
            Duration::from_millis(10),
            Duration::from_millis(1),
            Duration::ZERO,
        )
        .unwrap();
        worker.join().unwrap();
        assert_eq!(value, 42);
    }

    #[test]
    fn frozen_capture_wait_propagates_errors_before_and_after_first_frame() {
        let (sender, receiver) = mpsc::channel::<FrozenCaptureMessage<u8>>();
        sender
            .send(FrozenCaptureMessage::Finished(Err(anyhow!(
                "native failed"
            ))))
            .unwrap();
        assert_eq!(
            receive_frozen_capture(
                receiver,
                Duration::from_millis(10),
                Duration::from_millis(10),
                Duration::ZERO,
            )
            .unwrap_err()
            .to_string(),
            "native failed"
        );

        let (sender, receiver) = mpsc::channel::<FrozenCaptureMessage<u8>>();
        sender.send(FrozenCaptureMessage::NativeFrameReady).unwrap();
        sender
            .send(FrozenCaptureMessage::Finished(Err(anyhow!(
                "post-processing failed"
            ))))
            .unwrap();
        assert_eq!(
            receive_frozen_capture(
                receiver,
                Duration::from_millis(10),
                Duration::from_millis(10),
                Duration::ZERO,
            )
            .unwrap_err()
            .to_string(),
            "post-processing failed"
        );
    }

    #[test]
    fn frozen_capture_wait_uses_a_frame_that_arrives_just_after_the_limit() {
        // 12/25 實測：整個程式被卡住 19 秒，畫面比判定逾時晚 2 毫秒送到，不該因此失敗。
        let (sender, receiver) = mpsc::channel::<FrozenCaptureMessage<u8>>();
        let worker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            sender.send(FrozenCaptureMessage::NativeFrameReady).unwrap();
            sender
                .send(FrozenCaptureMessage::Finished(Ok(42_u8)))
                .unwrap();
        });
        let value = receive_frozen_capture(
            receiver,
            Duration::from_millis(1),
            Duration::from_millis(500),
            Duration::from_millis(2_000),
        )
        .unwrap();
        worker.join().unwrap();
        assert_eq!(value, 42);
    }

    #[test]
    fn frozen_capture_wait_still_fails_when_no_frame_comes_within_the_grace() {
        let (_sender, receiver) = mpsc::channel::<FrozenCaptureMessage<u8>>();
        let started = std::time::Instant::now();
        let error = receive_frozen_capture(
            receiver,
            Duration::from_millis(5),
            Duration::from_millis(10),
            Duration::from_millis(20),
        )
        .unwrap_err();
        assert!(error.to_string().contains("did not return a frame"));
        assert!(started.elapsed() >= Duration::from_millis(25));
    }

    #[test]
    fn the_first_capture_after_launch_waits_longer_for_windows() {
        assert_eq!(frozen_native_frame_timeout(false), Duration::from_secs(30));
        assert_eq!(frozen_native_frame_timeout(true), Duration::from_secs(8));
        assert!(FROZEN_LATE_FRAME_GRACE >= Duration::from_secs(1));
        // 只有成功拿到畫面後才改用 8 秒，失敗不算
        let source = include_str!("windows.rs");
        assert!(source.contains("if result.is_ok() {\n        FROZEN_CAPTURE_HAS_FRAME.store(true, Ordering::Release);"));
    }

    #[test]
    fn frozen_capture_wait_reports_a_disconnected_worker() {
        let (sender, receiver) = mpsc::channel::<FrozenCaptureMessage<u8>>();
        drop(sender);
        let error = receive_frozen_capture(
            receiver,
            Duration::from_millis(10),
            Duration::from_millis(10),
            Duration::ZERO,
        )
        .unwrap_err();
        assert!(error.to_string().contains("stopped unexpectedly"));
    }

    #[test]
    fn audio_config_rank_prefers_stereo_float_at_48khz() {
        let ideal = cpal::SupportedStreamConfig::new(
            2,
            48_000,
            cpal::SupportedBufferSize::Unknown,
            cpal::SampleFormat::F32,
        );
        let mono = cpal::SupportedStreamConfig::new(
            1,
            48_000,
            cpal::SupportedBufferSize::Unknown,
            cpal::SampleFormat::F32,
        );
        let integer = cpal::SupportedStreamConfig::new(
            2,
            48_000,
            cpal::SupportedBufferSize::Unknown,
            cpal::SampleFormat::I16,
        );
        let wrong_rate = cpal::SupportedStreamConfig::new(
            2,
            44_100,
            cpal::SupportedBufferSize::Unknown,
            cpal::SampleFormat::F32,
        );

        assert!(audio_config_rank(&ideal) < audio_config_rank(&mono));
        assert!(audio_config_rank(&ideal) < audio_config_rank(&integer));
        assert!(audio_config_rank(&ideal) < audio_config_rank(&wrong_rate));
    }

    #[test]
    fn crop_honors_row_padding_and_swaps_rgba_to_bgra() {
        let rgba = [
            1, 2, 3, 4, 5, 6, 7, 8, 99, 99, 99, 99, // row 0 + padding
            9, 10, 11, 12, 13, 14, 15, 16, 88, 88, 88, 88, // row 1 + padding
        ];
        let region = PixelRegion {
            x: 0,
            y: 0,
            width: 2,
            height: 2,
        };

        let cropped = crop_rgba_to_bgra(&rgba, 2, 2, 12, region);
        assert_eq!(cropped.len(), 2 * 2 * 4);
        assert_eq!(
            cropped,
            [3, 2, 1, 4, 7, 6, 5, 8, 11, 10, 9, 12, 15, 14, 13, 16]
        );
    }

    #[test]
    fn crop_produces_exact_frame_and_pads_out_of_bounds_pixels() {
        let rgba = [
            1, 2, 3, 255, 4, 5, 6, 255, // row 0
            7, 8, 9, 255, 10, 11, 12, 255, // row 1
        ];
        let region = PixelRegion {
            x: 1,
            y: 1,
            width: 2,
            height: 2,
        };

        let cropped = crop_rgba_to_bgra(&rgba, 2, 2, 8, region);
        assert_eq!(cropped.len(), 2 * 2 * 4);
        assert_eq!(&cropped[0..4], &[12, 11, 10, 255]);
        assert!(cropped[4..].iter().all(|byte| *byte == 0));
    }
}

// Raw WGC source for scrolling screenshots. No audio/encoder state is shared
// with recording, and invalid/changed geometry is never padded into an image.
struct WinScrollState {
    sender: Option<super::scroll_frames::ScrollFrameSender>,
    region: super::scroll::PixelRegion,
    identity: DisplayIdentity,
    geometry_checked_at: Instant,
    health: Arc<CaptureHealth>,
}

struct WinScrollHandler {
    state: Arc<Mutex<WinScrollState>>,
}

impl GraphicsCaptureApiHandler for WinScrollHandler {
    type Flags = Arc<Mutex<WinScrollState>>;
    type Error = Box<dyn std::error::Error + Send + Sync>;

    fn new(context: Context<Self::Flags>) -> std::result::Result<Self, Self::Error> {
        Ok(Self {
            state: context.flags,
        })
    }

    fn on_frame_arrived(
        &mut self,
        frame: &mut Frame,
        _control: InternalCaptureControl,
    ) -> std::result::Result<(), Self::Error> {
        let captured_at = Instant::now();
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.sender.is_none() || state.health.unexpected_failure().is_some() {
            return Ok(());
        }
        let width = frame.width() as usize;
        let height = frame.height() as usize;
        if width != state.identity.physical_width as usize
            || height != state.identity.physical_height as usize
        {
            state.health.report_capture_failure(
                "The selected display dimensions changed. Start a new scrolling capture.".into(),
            );
            return Ok(());
        }
        if state.geometry_checked_at.elapsed() >= Duration::from_millis(500) {
            let unchanged = current_display_identities()
                .ok()
                .and_then(|identities| unique_display_identity_index(&state.identity, &identities))
                .is_some();
            if !unchanged {
                state.health.report_capture_failure(
                    "The selected display changed. Start a new scrolling capture.".into(),
                );
                return Ok(());
            }
            state.geometry_checked_at = captured_at;
        }
        let region = state.region;
        let mut buffer = match frame.buffer() {
            Ok(buffer) => buffer,
            Err(error) => {
                state.health.report_capture_failure(format!(
                    "Scrolling capture could not read a frame: {error}"
                ));
                return Ok(());
            }
        };
        let pitch = buffer.row_pitch() as usize;
        let raw = buffer.as_raw_buffer();
        let valid = pitch >= width.saturating_mul(4)
            && raw.len() >= pitch.saturating_mul(height)
            && region.x as usize + region.width as usize <= width
            && region.y as usize + region.height as usize <= height;
        if !valid {
            state
                .health
                .report_capture_failure("Scrolling capture received an incomplete frame.".into());
            return Ok(());
        }
        let pixels = crop_rgba_to_bgra(
            raw,
            width,
            height,
            pitch,
            PixelRegion {
                x: region.x as usize,
                y: region.y as usize,
                width: region.width as usize,
                height: region.height as usize,
            },
        );
        state
            .sender
            .as_ref()
            .unwrap()
            .send(pixels, region.width, region.height, captured_at);
        Ok(())
    }

    fn on_closed(&mut self) -> std::result::Result<(), Self::Error> {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        state.health.report_unexpected_stop(
            "Windows Graphics Capture closed the scrolling capture.".into(),
        );
        state.sender.take();
        Ok(())
    }
}

struct WindowsScrollSession {
    control: Option<CaptureControl<WinScrollHandler, Box<dyn std::error::Error + Send + Sync>>>,
    state: Arc<Mutex<WinScrollState>>,
}

impl super::scroll::NativeScrollSource for WindowsScrollSession {
    fn stop(&mut self) -> Result<()> {
        let result = self
            .control
            .take()
            .map(|control| control.stop().map_err(|error| anyhow!("{error}")))
            .transpose();
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        state.sender.take();
        if current_display_identities().ok()
            .and_then(|identities| unique_display_identity_index(&state.identity, &identities)).is_none() {
            state.health.report_capture_failure("The selected display changed before scrolling capture finished.".into());
        }
        result.map(|_| ())
    }
}

pub(crate) fn start_scroll_source(
    display: &CapturedDisplay,
    region: super::scroll::PixelRegion,
    sender: super::scroll_frames::ScrollFrameSender,
    health: Arc<CaptureHealth>,
) -> Result<Box<dyn super::scroll::NativeScrollSource>> {
    let identity = display
        .display_identity
        .as_ref()
        .ok_or_else(|| anyhow!("The selected display identity is unavailable."))?;
    let monitor = resolve_recording_monitor(identity)?;
    let state = Arc::new(Mutex::new(WinScrollState {
        sender: Some(sender),
        region,
        identity: identity.clone(),
        geometry_checked_at: Instant::now(),
        health,
    }));
    let settings = Settings::new(
        monitor,
        CursorCaptureSettings::WithoutCursor,
        recording_draw_border_settings(),
        SecondaryWindowSettings::Default,
        recording_minimum_update_interval(),
        DirtyRegionSettings::Default,
        ColorFormat::Rgba8,
        Arc::clone(&state),
    );
    let control =
        WinScrollHandler::start_free_threaded(settings).map_err(|error| anyhow!("{error}"))?;
    Ok(Box::new(WindowsScrollSession {
        control: Some(control),
        state,
    }))
}
