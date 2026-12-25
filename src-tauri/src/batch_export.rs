//! Explicit batch copies of visible library files into a user-picked folder.

use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;

use serde::Serialize;
use tauri::{AppHandle, Manager, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

use crate::core::asset::CaptureKind;
use crate::core::library::is_portable_asset_filename;
use crate::state::AppState;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchExportResult {
    exported: usize,
    failed: Vec<String>,
}

fn validate_destination_folder(folder: &Path) -> Result<(), String> {
    if !std::fs::metadata(folder)
        .map_err(|error| error.to_string())?
        .file_type()
        .is_dir()
    {
        return Err("The selected destination is not a folder.".into());
    }
    Ok(())
}

/// The name a library file gets in the export folder. Index names only pass
/// the looser load check, so one with `:` (on Windows, a hidden stream of
/// another file), a trailing dot or space, or a device name is exported as
/// `<id>.<extension>` instead. The library itself is left unchanged.
fn export_filename(id: uuid::Uuid, kind: CaptureKind, filename: &str) -> String {
    if is_portable_asset_filename(filename) {
        return filename.to_string();
    }
    let extension = std::path::Path::new(filename)
        .extension()
        .and_then(|part| part.to_str())
        .filter(|part| !part.is_empty() && part.len() <= 8 && part.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or(match kind {
            CaptureKind::Image => "png",
            CaptureKind::Gif => "gif",
            CaptureKind::Video => "mp4",
        });
    format!("{}.{extension}", id.to_string().to_lowercase())
}

/// `name (2).png`, the name shortened so the number still fits in 255 characters
fn numbered_name(stem: &str, suffix: u32, extension: &str) -> String {
    let fits = |name: &str| name.len() <= 255 && name.encode_utf16().count() <= 255;
    let mut stem = stem.to_string();
    loop {
        let name = format!("{stem} ({suffix}).{extension}");
        if fits(&name) || stem.is_empty() {
            return name;
        }
        stem.pop();
        // a shortened name must not end in a space or a dot either
        while stem.ends_with([' ', '.']) {
            stem.pop();
        }
    }
}

fn copy_without_overwrite(source: &mut File, folder: &Path, filename: &str) -> io::Result<()> {
    let path = Path::new(filename);
    let stem = path.file_stem().and_then(|part| part.to_str()).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid filename"))?;
    let extension = path.extension().and_then(|part| part.to_str()).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid extension"))?;
    for suffix in 1..=1000 {
        let name = if suffix == 1 { filename.to_string() } else { numbered_name(stem, suffix, extension) };
        let destination = folder.join(name);
        let mut output = match OpenOptions::new().write(true).create_new(true).open(&destination) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        };
        let result = (|| {
            io::copy(source, &mut output)?;
            // AzuMeowSnap: the copy keeps the capture's date so it sorts with
            // the original in File Explorer. Only the new file is touched; a
            // date that cannot be read or set never fails the export.
            if let Ok(modified) = source.metadata().and_then(|metadata| metadata.modified()) {
                let _ = output.set_modified(modified);
            }
            output.sync_all()
        })();
        if result.is_err() { let _ = std::fs::remove_file(&destination); }
        return result;
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "too many files with this name"))
}

#[tauri::command]
pub async fn export_selected_assets(
    window: WebviewWindow,
    app: AppHandle,
    ids: Vec<String>,
) -> Result<Option<BatchExportResult>, String> {
    if window.label() != "library" { return Err("Only the library can export selected files.".into()); }
    if ids.is_empty() || ids.len() > 500 { return Err("Select between 1 and 500 files.".into()); }
    let parsed = ids.iter().map(|id| uuid::Uuid::parse_str(id).map_err(|_| "Invalid selection.".to_string())).collect::<Result<Vec<_>, _>>()?;
    if parsed.iter().copied().collect::<HashSet<_>>().len() != parsed.len() {
        return Err("The selection contains duplicate files.".into());
    }
    let dialog_app = app.clone();
    let folder = tauri::async_runtime::spawn_blocking(move || {
        dialog_app.dialog().file().blocking_pick_folder().and_then(|path| path.into_path().ok())
    }).await.map_err(|error| format!("Could not open the folder picker: {error}"))?;
    let Some(folder) = folder else { return Ok(None); };
    tauri::async_runtime::spawn_blocking(move || {
        validate_destination_folder(&folder)?;
        let state = app.state::<AppState>();
        let (mut files, mut failed) = {
            let mut context = state.library.lock().unwrap();
            let library = context.library().map_err(|error| error.to_string())?;
            let mut files = Vec::new();
            let mut failed = Vec::new();
            for id in parsed {
                let Some(asset) = library.asset_by_id(&id) else { failed.push(id.to_string()); continue; };
                if asset.trashed_at.is_some() || asset.ocr_text.is_some() {
                    failed.push(asset.filename.clone()); continue;
                }
                match library.readable_asset_url(asset).and_then(|path| File::open(path).map_err(Into::into)) {
                    Ok(source) => files.push((export_filename(asset.id, asset.kind, &asset.filename), source)),
                    Err(_) => failed.push(asset.filename.clone()),
                }
            }
            (files, failed)
        };
        let mut exported = 0;
        for (filename, mut source) in files.drain(..) {
            if copy_without_overwrite(&mut source, &folder, &filename).is_ok() { exported += 1; }
            else { failed.push(filename); }
        }
        Ok(Some(BatchExportResult { exported, failed }))
    }).await.map_err(|_| "Export stopped unexpectedly.".to_string())?
}

/// 錄 GIF 與短影片：the export name of a recorded GIF's kept MP4: the GIF's
/// own name with `.mp4`, so the two sit side by side in the folder.
fn source_video_filename(id: uuid::Uuid, gif_filename: &str) -> String {
    let gif = export_filename(id, CaptureKind::Gif, gif_filename);
    let stem = Path::new(&gif).file_stem().and_then(|stem| stem.to_str()).unwrap_or("recording");
    format!("{stem}.mp4")
}

/// Saves the silent MP4 kept with a recorded GIF into a folder the user picks.
#[tauri::command]
pub async fn export_source_video(
    window: WebviewWindow,
    app: AppHandle,
    id: String,
) -> Result<Option<BatchExportResult>, String> {
    if window.label() != "library" { return Err("Only the library can export files.".into()); }
    let parsed = uuid::Uuid::parse_str(&id).map_err(|_| "Invalid selection.".to_string())?;
    {
        let state = app.state::<AppState>();
        let mut context = state.library.lock().unwrap();
        let library = context.library().map_err(|error| error.to_string())?;
        if library.source_video(&parsed).is_none() {
            return Err("This GIF has no original video.".into());
        }
    }
    let dialog_app = app.clone();
    let folder = tauri::async_runtime::spawn_blocking(move || {
        dialog_app.dialog().file().blocking_pick_folder().and_then(|path| path.into_path().ok())
    }).await.map_err(|error| format!("Could not open the folder picker: {error}"))?;
    let Some(folder) = folder else { return Ok(None); };
    tauri::async_runtime::spawn_blocking(move || {
        validate_destination_folder(&folder)?;
        let state = app.state::<AppState>();
        let (filename, mut source) = {
            let mut context = state.library.lock().unwrap();
            let library = context.library().map_err(|error| error.to_string())?;
            let asset = library.asset_by_id(&parsed).ok_or("The capture could not be found.")?;
            let path = library.source_video(&parsed).ok_or("This GIF has no original video.")?;
            (source_video_filename(asset.id, &asset.filename), File::open(path).map_err(|error| error.to_string())?)
        };
        Ok(Some(match copy_without_overwrite(&mut source, &folder, &filename) {
            Ok(()) => BatchExportResult { exported: 1, failed: Vec::new() },
            Err(_) => BatchExportResult { exported: 0, failed: vec![filename] },
        }))
    }).await.map_err(|_| "Export stopped unexpectedly.".to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_kept_video_is_named_after_its_gif() {
        let id = uuid::Uuid::nil();
        assert_eq!(source_video_filename(id, "動畫 12-25.gif"), "動畫 12-25.mp4");
        assert_eq!(source_video_filename(id, "CON.gif"), "00000000-0000-0000-0000-000000000000.mp4");
    }

    #[test]
    fn existing_file_is_never_overwritten() {
        let folder = tempfile::tempdir().unwrap();
        let source_path = folder.path().join("source");
        std::fs::write(&source_path, b"new").unwrap();
        std::fs::write(folder.path().join("capture.png"), b"old").unwrap();
        copy_without_overwrite(&mut File::open(source_path).unwrap(), folder.path(), "capture.png").unwrap();
        assert_eq!(std::fs::read(folder.path().join("capture.png")).unwrap(), b"old");
        assert_eq!(std::fs::read(folder.path().join("capture (2).png")).unwrap(), b"new");
    }

    #[test]
    fn a_long_name_is_shortened_to_fit_the_number() {
        let folder = tempfile::tempdir().unwrap();
        let source_path = folder.path().join("source");
        std::fs::write(&source_path, b"new").unwrap();
        // 255 個字元的檔名本身可以用，加上「 (2)」就太長
        for (index, stem) in ["a".repeat(251), "截".repeat(251), format!("{} {}", "b".repeat(240), "c".repeat(10))].into_iter().enumerate() {
            let output = folder.path().join(format!("out-{index}"));
            std::fs::create_dir(&output).unwrap();
            let name = format!("{stem}.png");
            assert_eq!(name.encode_utf16().count(), 255);
            std::fs::write(output.join(&name), b"old").unwrap();
            copy_without_overwrite(&mut File::open(&source_path).unwrap(), &output, &name).unwrap();
            assert_eq!(std::fs::read(output.join(&name)).unwrap(), b"old");
            let copied: Vec<_> = std::fs::read_dir(&output).unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .filter(|file| *file != name).collect();
            assert_eq!(copied.len(), 1, "{copied:?}");
            assert!(copied[0].ends_with(" (2).png") && copied[0].encode_utf16().count() <= 255, "{copied:?}");
            assert_eq!(std::fs::read(output.join(&copied[0])).unwrap(), b"new");
        }
        assert_eq!(numbered_name("short", 3, "png"), "short (3).png");
        assert!(!numbered_name(&format!("{}  ", "x".repeat(250)), 2, "png").contains("  ("));
    }

    #[test]
    fn copy_keeps_the_original_modified_time_and_leaves_the_original_alone() {
        use std::time::{Duration, SystemTime};
        let folder = tempfile::tempdir().unwrap();
        let output = folder.path().join("out");
        std::fs::create_dir(&output).unwrap();
        let source_path = folder.path().join("capture.png");
        std::fs::write(&source_path, b"image").unwrap();
        let week_ago = SystemTime::now() - Duration::from_secs(7 * 24 * 60 * 60);
        File::options().write(true).open(&source_path).unwrap().set_modified(week_ago).unwrap();
        let before = std::fs::metadata(&source_path).unwrap().modified().unwrap();

        copy_without_overwrite(&mut File::open(&source_path).unwrap(), &output, "capture.png").unwrap();

        let copied = std::fs::metadata(output.join("capture.png")).unwrap().modified().unwrap();
        let gap = copied.duration_since(before).unwrap_or_else(|error| error.duration());
        assert!(gap < Duration::from_secs(2), "the copy is dated like the capture, not today ({gap:?})");
        assert_eq!(std::fs::metadata(&source_path).unwrap().modified().unwrap(), before, "the original's date is untouched");
        assert_eq!(std::fs::read(output.join("capture.png")).unwrap(), b"image");
    }

    #[test]
    fn unsafe_index_names_are_exported_under_the_asset_id() {
        let id = uuid::Uuid::parse_str("0f8fad5b-d9cb-469f-a165-70867728950e").unwrap();
        let by_id = |extension: &str| format!("0f8fad5b-d9cb-469f-a165-70867728950e.{extension}");
        for (filename, kind, expected) in [
            ("a.png:hidden", CaptureKind::Image, by_id("png")),
            ("a:b.png", CaptureKind::Image, by_id("png")),
            ("shot.png.", CaptureKind::Image, by_id("png")),
            ("shot.png ", CaptureKind::Image, by_id("png")),
            ("CON.png", CaptureKind::Image, by_id("png")),
            ("com1.mp4", CaptureKind::Video, by_id("mp4")),
            ("a|b.gif", CaptureKind::Gif, by_id("gif")),
            ("a?b.mov", CaptureKind::Video, by_id("mov")),
            ("tab\there.png", CaptureKind::Image, by_id("png")),
            ("noextension", CaptureKind::Gif, by_id("gif")),
        ] {
            assert_eq!(export_filename(id, kind, filename), expected, "{filename:?}");
        }
        for filename in ["20240101-120000-abc.png", "我的截圖.png", "a.b.mp4", "CONSOLE.png"] {
            assert_eq!(export_filename(id, CaptureKind::Image, filename), filename);
        }
    }

    #[test]
    fn a_stream_name_never_writes_into_an_existing_export_file() {
        let folder = tempfile::tempdir().unwrap();
        let output = folder.path().join("out");
        std::fs::create_dir(&output).unwrap();
        std::fs::write(output.join("a.png"), b"old").unwrap();
        let source_path = folder.path().join("source");
        std::fs::write(&source_path, b"new").unwrap();
        let id = uuid::Uuid::new_v4();
        let name = export_filename(id, CaptureKind::Image, "a.png:hidden");
        copy_without_overwrite(&mut File::open(&source_path).unwrap(), &output, &name).unwrap();
        assert_eq!(std::fs::read(output.join("a.png")).unwrap(), b"old");
        assert_eq!(std::fs::read(output.join(format!("{id}.png"))).unwrap(), b"new");
        let names: Vec<_> = std::fs::read_dir(&output).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        assert_eq!(names.len(), 2, "{names:?}");
    }

    #[test]
    fn plain_directory_is_valid_export_destination() {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(validate_destination_folder(folder.path()), Ok(()));
    }

    #[test]
    fn plain_file_and_missing_path_are_not_valid_export_destinations() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("capture.png");
        std::fs::write(&file, b"image").unwrap();
        assert_eq!(
            validate_destination_folder(&file),
            Err("The selected destination is not a folder.".into())
        );
        assert!(validate_destination_folder(&folder.path().join("missing")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn directory_symlink_is_valid_export_destination() {
        use std::os::unix::fs::symlink;

        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("target");
        let link = folder.path().join("link");
        std::fs::create_dir(&target).unwrap();
        symlink(&target, &link).unwrap();
        assert_eq!(validate_destination_folder(&link), Ok(()));
    }

    #[cfg(unix)]
    #[test]
    fn file_and_broken_symlinks_are_not_valid_export_destinations() {
        use std::os::unix::fs::symlink;

        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("capture.png");
        let file_link = folder.path().join("file-link");
        let broken_link = folder.path().join("broken-link");
        std::fs::write(&file, b"image").unwrap();
        symlink(&file, &file_link).unwrap();
        symlink(folder.path().join("missing"), &broken_link).unwrap();
        assert_eq!(
            validate_destination_folder(&file_link),
            Err("The selected destination is not a folder.".into())
        );
        assert!(validate_destination_folder(&broken_link).is_err());
    }
}
