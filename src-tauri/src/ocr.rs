//! Local OCR for screen selections and saved screenshots.

use anyhow::{anyhow, Result};
use std::path::Path;

mod compatibility;
#[cfg(any(target_os = "linux", all(test, unix)))]
mod linux;
mod paddle;
#[cfg(target_os = "linux")]
use linux::recognize_text as recognize_native;
#[cfg(any(windows, test))]
mod windows_small_text;
#[cfg(any(windows, test))]
mod cjk_spacing;

/// 阿梓喵截：Windows 沒有任何可以辨識文字的語言時回這個，畫面上改說怎麼加語言。
#[derive(Debug)]
pub struct NoRecognitionLanguage;

impl std::fmt::Display for NoRecognitionLanguage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Windows has no text recognition language installed")
    }
}

impl std::error::Error for NoRecognitionLanguage {}

/// The UI dictionary key shown when Windows has no recognition language.
pub const NO_LANGUAGE_MESSAGE: &str = "Windows can't read text yet. Add a language in Settings > Time & language > Language & region, then try again.";

/// What the window shows when local recognition fails.
pub fn failure_message(error: &anyhow::Error) -> &'static str {
    if error.downcast_ref::<NoRecognitionLanguage>().is_some() {
        NO_LANGUAGE_MESSAGE
    } else {
        "Local OCR failed."
    }
}

/// Tauri resolves resource_dir for both installed packages and Cargo builds.
pub fn recognize_text(png: &[u8], resources: Option<&Path>) -> Result<String> {
    let model = recognize_bundled_text(png, resources);
    with_native_fallback(model, compatibility::system_hint, || recognize_native(png))
}

pub(crate) fn recognize_bundled_text(png: &[u8], resources: Option<&Path>) -> Result<String> {
    let root = resources.ok_or_else(|| anyhow!("OCR resource directory unavailable"))?;
    paddle::recognize(&root.join("ocr-runtime"), png)
}

fn with_native_fallback(
    model: Result<String>,
    hint: impl FnOnce() -> Option<compatibility::Script>,
    native: impl FnOnce() -> Result<String>,
) -> Result<String> {
    match model {
        Ok(text) if text.trim().is_empty() => native().or(Ok(String::new())),
        Ok(text) => {
            if let Some(script) = hint() {
                if let Ok(alternate) = native() {
                    if script.confirms(&alternate, &text) {
                        return Ok(alternate);
                    }
                }
            }
            Ok(text)
        }
        Err(_) => {
            log::debug!("Bundled OCR unavailable; using the local system recognizer");
            native()
        }
    }
}

#[cfg(any(windows, test))]
fn run_with_one_retry<T, E>(
    mut operation: impl FnMut() -> Result<T, E>,
) -> (Result<T, E>, Option<E>) {
    match operation() {
        Ok(value) => (Ok(value), None),
        Err(first_error) => (operation(), Some(first_error)),
    }
}

#[cfg(windows)]
fn rgba_to_bgra_in_place(bytes: &mut [u8]) {
    for pixel in bytes.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
}

#[cfg(target_os = "macos")]
fn make_macos_text_request() -> objc2::rc::Retained<objc2_vision::VNRecognizeTextRequest> {
    use objc2_vision::{VNRecognizeTextRequest, VNRequestTextRecognitionLevel};

    let request = VNRecognizeTextRequest::new();
    request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
    request.setUsesLanguageCorrection(true);
    request.setAutomaticallyDetectsLanguage(true);
    request
}

#[cfg(target_os = "macos")]
fn recognize_native(png: &[u8]) -> Result<String> {
    use objc2::rc::Retained;
    use objc2::AnyThread;
    use objc2_foundation::{NSArray, NSData, NSDictionary};
    use objc2_vision::{VNImageRequestHandler, VNRecognizedTextObservation};

    let data = NSData::with_bytes(png);
    let handler = VNImageRequestHandler::initWithData_options(
        VNImageRequestHandler::alloc(),
        &data,
        &NSDictionary::new(),
    );

    let request = make_macos_text_request();

    let request_ref: &objc2_vision::VNRequest = &request;
    let requests: Retained<NSArray<objc2_vision::VNRequest>> = NSArray::from_slice(&[request_ref]);
    let result = handler.performRequests_error(&requests);
    if result.is_err() {
        return Err(anyhow!("Text Recognition Failed"));
    }

    let mut lines = Vec::new();
    if let Some(observations) = request.results() {
        for observation in observations.iter() {
            if let Ok(recognized) = observation.downcast::<VNRecognizedTextObservation>() {
                let candidates = recognized.topCandidates(1);
                if let Some(top) = candidates.firstObject() {
                    lines.push(top.string().to_string());
                }
            }
        }
    }
    let text = lines.join("\n");
    // A successful recognition with no characters is a normal empty result.
    Ok(text)
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::make_macos_text_request;

    #[test]
    fn blank_image_is_a_successful_empty_local_result() {
        let image = image::RgbaImage::from_pixel(320, 180, image::Rgba([255, 255, 255, 255]));
        let mut png = std::io::Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).unwrap();
        assert!(super::recognize_native(&png.into_inner())
            .unwrap()
            .trim()
            .is_empty());
    }

    #[test]
    fn macos_request_uses_automatic_language_detection() {
        let request = make_macos_text_request();
        assert!(request.automaticallyDetectsLanguage());
    }
}

#[cfg(windows)]
fn recognize_native(png: &[u8]) -> Result<String> {
    use windows::Media::Ocr::OcrEngine;

    let rgba = image::load_from_memory(png)
        .map_err(|error| anyhow!("{error}"))?
        .into_rgba8();
    // WinRT can fail on first use while the installed language pack warms up.
    // Only retry the system recognizer, never the already-attempted model.
    let (result, _) = run_with_one_retry(|| {
        let engine = windows_engine()?;
        let max_dimension = OcrEngine::MaxImageDimension().map_err(|error| anyhow!("{error}"))?;
        windows_small_text::recognize(&rgba, max_dimension, |image| {
            recognize_windows_image(&engine, image)
        })
    });
    result
}

/// 依 Windows 的語言清單挑第一個能辨識的語言（例如繁中、英文）；清單裡都不能用時，
/// 改用這台電腦裝好的任何一種辨識語言。
#[cfg(windows)]
fn windows_engine() -> Result<windows::Media::Ocr::OcrEngine> {
    use windows::Media::Ocr::OcrEngine;
    let profile = OcrEngine::TryCreateFromUserProfileLanguages().ok();
    let available = || {
        OcrEngine::AvailableRecognizerLanguages()
            .map(|languages| languages.into_iter().collect::<Vec<_>>())
            .map_err(|error| anyhow!("{error}"))
    };
    pick_engine(profile, available, |language| {
        OcrEngine::TryCreateFromLanguage(language).map_err(|error| anyhow!("{error}"))
    })
}

/// 挑辨識引擎。只有「清單讀得到、而且一種語言都沒裝」才回 `NoRecognitionLanguage`
/// （畫面會請使用者去加語言）；讀不到清單、或裝了卻開不起來，是一般的辨識失敗，
/// 原本的錯誤記進紀錄檔（審查 B7）。
#[cfg(any(windows, test))]
fn pick_engine<Engine, Language>(
    profile: Option<Engine>,
    available: impl FnOnce() -> Result<Vec<Language>>,
    mut create: impl FnMut(&Language) -> Result<Engine>,
) -> Result<Engine> {
    if let Some(engine) = profile {
        return Ok(engine);
    }
    let languages = available().map_err(|error| anyhow!("Windows OCR languages could not be listed: {error}"))?;
    if languages.is_empty() {
        return Err(NoRecognitionLanguage.into());
    }
    let mut last_error = None;
    for language in &languages {
        match create(language) {
            Ok(engine) => {
                log::info!("Windows OCR: no profile language can read text; using another installed one");
                return Ok(engine);
            }
            Err(error) => last_error = Some(error),
        }
    }
    Err(anyhow!(
        "none of the {} installed Windows OCR languages could start: {}",
        languages.len(),
        last_error.map(|error| error.to_string()).unwrap_or_default()
    ))
}

/// 英文重讀最多等這麼久；等不到就用第一次的結果（審查 B5）。
#[cfg(windows)]
const ENGLISH_READING_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);

/// 中文、日文辨識時，整行英文會被黏成一個字；這時再用這台電腦
/// 裝好的英文辨識讀一次那幾行。沒有英文辨識、讀失敗或太久就照原本的。
#[cfg(windows)]
fn recognize_windows_image(
    engine: &windows::Media::Ocr::OcrEngine,
    image: &image::RgbaImage,
) -> Result<String> {
    let lines = read_windows_lines(engine, image)?;
    let english = if lines.iter().any(|line| cjk_spacing::needs_english_reading(&line.text)) {
        english_lines(engine, image)
    } else {
        Vec::new()
    };
    // A successful recognition with no characters is a normal empty result.
    Ok(cjk_spacing::merge_english_lines(&lines, &english).join("\n"))
}

#[cfg(windows)]
fn english_lines(engine: &windows::Media::Ocr::OcrEngine, image: &image::RgbaImage) -> Vec<cjk_spacing::ReadLine> {
    use windows::Media::Ocr::OcrEngine;
    let Some(current) = engine
        .RecognizerLanguage()
        .and_then(|language| language.LanguageTag())
        .ok()
        .map(|tag| tag.to_string())
    else {
        return Vec::new();
    };
    if !rereads_english_for(&current) {
        return Vec::new();
    }
    let Some(english) = OcrEngine::AvailableRecognizerLanguages().ok().and_then(|languages| {
        languages
            .into_iter()
            .filter_map(|language| language.LanguageTag().ok().map(|tag| tag.to_string()))
            .find(|tag| tag.starts_with("en"))
    }) else {
        return Vec::new();
    };
    // WinRT 的辨識沒有逾時，放到另一條執行緒等，太久就不等了。
    let image = image.clone();
    let read = run_with_timeout(ENGLISH_READING_TIMEOUT, move || -> Result<Vec<cjk_spacing::ReadLine>> {
        let language = windows::Globalization::Language::CreateLanguage(&windows::core::HSTRING::from(english))
            .map_err(|error| anyhow!("{error}"))?;
        let engine = OcrEngine::TryCreateFromLanguage(&language).map_err(|error| anyhow!("{error}"))?;
        read_windows_lines(&engine, &image)
    });
    match read {
        Some(Ok(lines)) => lines,
        Some(Err(error)) => {
            log::debug!("Windows OCR: English reading skipped: {error}");
            Vec::new()
        }
        None => {
            log::warn!("Windows OCR: English reading took too long; keeping the first reading");
            Vec::new()
        }
    }
}

/// 英文重讀只給中文、日文辨識。韓文用空格分詞，英文辨識讀不了韓文字（審查 A2）。
#[cfg(any(windows, test))]
fn rereads_english_for(language_tag: &str) -> bool {
    ["zh", "ja"].iter().any(|prefix| {
        language_tag == *prefix || language_tag.starts_with(&format!("{prefix}-"))
    })
}

/// 在另一條執行緒跑 `work`，超過 `timeout` 就回 `None`（那條執行緒做完自己結束）。
#[cfg(any(windows, test))]
fn run_with_timeout<T: Send + 'static>(
    timeout: std::time::Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (sender, receiver) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("azu-ocr-english".into())
        .spawn(move || {
            let _ = sender.send(work());
        });
    if spawned.is_err() {
        return None;
    }
    receiver.recv_timeout(timeout).ok()
}

#[cfg(windows)]
fn read_windows_lines(
    engine: &windows::Media::Ocr::OcrEngine,
    image: &image::RgbaImage,
) -> Result<Vec<cjk_spacing::ReadLine>> {
    use windows::Graphics::Imaging::BitmapPixelFormat;
    use windows::Storage::Streams::DataWriter;

    let (width, height) = image.dimensions();
    let mut raw = image.as_raw().clone();
    // Windows.Media.Ocr expects the same BGRA8 SoftwareBitmap shape used by
    // Microsoft's OCR samples. `image` decodes to RGBA8, so swap red and blue
    // before declaring the WinRT buffer as BGRA8. Declaring RGBA8 here causes
    // RecognizeAsync to reject otherwise valid screenshots on Windows 11.
    rgba_to_bgra_in_place(&mut raw);

    // Write the pixel bytes into an IBuffer via DataWriter (the windows crate
    // no longer exposes Buffer::as_mut for raw writes).
    let writer = DataWriter::new().map_err(|error| anyhow!("{error}"))?;
    writer
        .WriteBytes(&raw)
        .map_err(|error| anyhow!("{error}"))?;
    let buffer = writer.DetachBuffer().map_err(|error| anyhow!("{error}"))?;

    let bitmap = windows::Graphics::Imaging::SoftwareBitmap::CreateCopyFromBuffer(
        &buffer,
        BitmapPixelFormat::Bgra8,
        width as i32,
        height as i32,
    )
    .map_err(|error| anyhow!("{error}"))?;

    let operation = engine
        .RecognizeAsync(&bitmap)
        .map_err(|error| anyhow!("{error}"))?;
    let result = operation.join().map_err(|error| anyhow!("{error}"))?;

    let mut lines = Vec::new();
    let ocr_lines = result.Lines().map_err(|error| anyhow!("{error}"))?;
    for line in ocr_lines {
        // 中文字之間 Windows 會多放空格（「今 天」），之後由 cjk_spacing 拿掉。
        let text = line.Text().map_err(|error| anyhow!("{error}"))?.to_string();
        let (mut top, mut bottom) = (f32::MAX, f32::MIN);
        for word in line.Words().map_err(|error| anyhow!("{error}"))? {
            if let Ok(rect) = word.BoundingRect() {
                top = top.min(rect.Y);
                bottom = bottom.max(rect.Y + rect.Height);
            }
        }
        if top > bottom {
            (top, bottom) = (0.0, 0.0);
        }
        lines.push(cjk_spacing::ReadLine { text, top, bottom });
    }
    Ok(lines)
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::rgba_to_bgra_in_place;

    fn encode_png(image: &image::RgbaImage) -> Vec<u8> {
        let mut png = std::io::Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).unwrap();
        png.into_inner()
    }

    #[test]
    fn windows_native_blank_narrow_crop_is_successful_empty() {
        let image = image::RgbaImage::from_pixel(295, 35, image::Rgba([255; 4]));
        let text = super::recognize_native(&encode_png(&image))
            .expect("Windows OCR and a user-profile OCR language pack must be available");
        assert!(text.trim().is_empty());
    }

    #[test]
    fn windows_native_narrow_text_crop_is_readable() {
        // Reuse public, generated test pixels; no issue screenshot or private
        // capture is stored. Match the reported 295 x 35 crop at 100% scale.
        let source = image::load_from_memory(include_bytes!("../tests/fixtures/linux-ocr.png"))
            .unwrap()
            .to_rgba8();
        let scaled =
            image::imageops::resize(&source, 295, 55, image::imageops::FilterType::Lanczos3);
        let image = image::imageops::crop_imm(&scaled, 0, 10, 295, 35).to_image();
        let text = super::recognize_native(&encode_png(&image))
            .expect("Windows OCR and a user-profile OCR language pack must be available");
        let compact: String = text
            .chars()
            .filter(|character| !character.is_whitespace())
            .collect();
        assert!(
            compact.to_uppercase().contains("KIRI"),
            "Narrow local OCR fixture was not recognized"
        );
    }

    /// 實測用（12/29）：拿自己產生的測試圖跑一次這台電腦的 Windows 文字辨識，
    /// 印出結果。圖的路徑放在 AZUSNAP_TEST_OCR_IMAGE。
    #[test]
    #[ignore = "needs a generated image at AZUSNAP_TEST_OCR_IMAGE"]
    fn windows_ocr_reads_a_generated_image() {
        let path = std::env::var("AZUSNAP_TEST_OCR_IMAGE").expect("AZUSNAP_TEST_OCR_IMAGE");
        let png = std::fs::read(path).unwrap();
        let text = super::recognize_text(&png, None).unwrap();
        println!("---OCR---\n{text}\n---END---");
        assert!(!text.trim().is_empty());
    }

    /// 審查 B4：量英文重讀多花多少時間。AZUSNAP_TEST_OCR_TIMING 放一張 1080p 的圖。
    #[test]
    #[ignore = "needs a generated 1080p image at AZUSNAP_TEST_OCR_TIMING"]
    fn windows_ocr_english_rereading_cost() {
        let png = std::fs::read(std::env::var("AZUSNAP_TEST_OCR_TIMING").unwrap()).unwrap();
        let image = image::load_from_memory(&png).unwrap().into_rgba8();
        let engine = super::windows_engine().unwrap();
        // 先暖機一次，不算時間。
        super::recognize_windows_image(&engine, &image).unwrap();
        let rounds = 5;
        let started = std::time::Instant::now();
        for _ in 0..rounds {
            super::read_windows_lines(&engine, &image).unwrap();
        }
        let once = started.elapsed() / rounds;
        let started = std::time::Instant::now();
        let mut text = String::new();
        for _ in 0..rounds {
            text = super::recognize_windows_image(&engine, &image).unwrap();
        }
        let with_english = started.elapsed() / rounds;
        println!("TIMING {}x{} once={once:?} with_english={with_english:?}", image.width(), image.height());
        println!("---OCR---\n{text}\n---END---");
    }

    #[test]
    fn converts_decoded_rgba_pixels_to_windows_bgra_order() {
        let mut pixels = vec![1, 2, 3, 4, 10, 20, 30, 40];
        rgba_to_bgra_in_place(&mut pixels);
        assert_eq!(pixels, [3, 2, 1, 4, 30, 20, 10, 40]);
    }
}

#[cfg(test)]
mod routing_tests {
    use super::*;

    /// 審查 B7：只有「清單讀得到而且是空的」才說沒裝語言。
    #[test]
    fn only_an_empty_language_list_means_no_language_is_installed() {
        let none = pick_engine::<u8, &str>(None, || Ok(vec![]), |_| Ok(1)).unwrap_err();
        assert_eq!(failure_message(&none), NO_LANGUAGE_MESSAGE);

        let unlisted = pick_engine::<u8, &str>(None, || Err(anyhow!("RPC failed")), |_| Ok(1)).unwrap_err();
        assert_eq!(failure_message(&unlisted), "Local OCR failed.");
        assert!(unlisted.to_string().contains("RPC failed"), "the original error is kept for the log");

        let broken = pick_engine::<u8, &str>(None, || Ok(vec!["zh-Hant-TW", "en-US"]), |_| Err(anyhow!("busy")))
            .unwrap_err();
        assert_eq!(failure_message(&broken), "Local OCR failed.");
        assert!(broken.to_string().contains("busy"));

        let mut tried = Vec::new();
        let second = pick_engine(None, || Ok(vec!["zh-Hant-TW", "en-US"]), |language| {
            tried.push(*language);
            if *language == "en-US" { Ok(7) } else { Err(anyhow!("busy")) }
        });
        assert_eq!(second.unwrap(), 7);
        assert_eq!(tried, ["zh-Hant-TW", "en-US"]);
        assert_eq!(pick_engine::<u8, &str>(Some(3), || panic!("not listed"), |_| panic!("not created")).unwrap(), 3);
    }

    /// 審查 A2：英文重讀只給中文、日文，韓文不重讀。
    #[test]
    fn english_is_read_again_only_for_chinese_and_japanese() {
        for tag in ["zh-Hant-TW", "zh-Hans-CN", "zh", "ja", "ja-JP"] {
            assert!(rereads_english_for(tag), "{tag}");
        }
        for tag in ["ko", "ko-KR", "en-US", "de-DE", "zhx", ""] {
            assert!(!rereads_english_for(tag), "{tag}");
        }
    }

    /// 審查 B5：等太久就不等，回 None；做得完就回結果。
    #[test]
    fn a_slow_reading_is_abandoned_after_the_timeout() {
        let started = std::time::Instant::now();
        let slow = run_with_timeout(std::time::Duration::from_millis(50), || {
            std::thread::sleep(std::time::Duration::from_secs(2));
            1
        });
        assert_eq!(slow, None);
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        assert_eq!(run_with_timeout(std::time::Duration::from_secs(5), || 2), Some(2));
    }

    #[test]
    fn recognized_model_text_only_uses_the_model() {
        let text = with_native_fallback(
            Ok("bonjour 日本語 中文".into()),
            || None,
            || panic!("unexpected native OCR"),
        )
        .unwrap();
        assert_eq!(text, "bonjour 日本語 中文");
    }

    #[test]
    fn compatibility_hint_only_overrides_with_confirmed_image_text() {
        let recognize = |alternate: &str| {
            with_native_fallback(
                Ok("API 判".into()),
                || Some(compatibility::Script::Hangul),
                || Ok(alternate.into()),
            )
            .unwrap()
        };
        assert_eq!(recognize("API 한국"), "API 한국");
        assert_eq!(recognize("API 한"), "API 判");
        assert_eq!(recognize(""), "API 判");
    }

    #[test]
    fn empty_or_unavailable_model_uses_the_system_recognizer() {
        for result in [Ok(String::new()), Err(anyhow!("model unavailable"))] {
            assert_eq!(
                with_native_fallback(result, || None, || Ok("한글".into())).unwrap(),
                "한글"
            );
        }
        assert_eq!(
            with_native_fallback(
                Ok(String::new()),
                || None,
                || Err(anyhow!("no system engine"))
            )
            .unwrap(),
            ""
        );
        assert!(with_native_fallback(
            Err(anyhow!("model unavailable")),
            || None,
            || Err(anyhow!("no system engine"))
        )
        .is_err());
    }

    #[test]
    fn local_retry_runs_at_most_twice_and_preserves_the_first_error() {
        let mut attempts = 0;
        let (result, first_error) = run_with_one_retry(|| {
            attempts += 1;
            if attempts == 1 {
                Err("cold start")
            } else {
                Ok("recognized")
            }
        });
        assert_eq!(attempts, 2);
        assert_eq!(result, Ok("recognized"));
        assert_eq!(first_error, Some("cold start"));

        let mut successful_attempts = 0;
        let (result, first_error) = run_with_one_retry(|| {
            successful_attempts += 1;
            Ok::<_, &str>("recognized")
        });
        assert_eq!(successful_attempts, 1);
        assert_eq!(result, Ok("recognized"));
        assert_eq!(first_error, None);
    }
}
