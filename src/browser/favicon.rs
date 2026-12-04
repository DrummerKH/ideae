//! A page's icon for its tab: Chrome loads it, as the page's own request
//! would (its cache, its cookies), once per address; made small, it is kept
//! in memory for every tab that shows it and on disk for the next start.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use base64::Engine as _;
use gpui_kit::{Image, ImageFormat};

/// Icons kept, found or not: a tab and its pages ask the same few again.
const KEPT: usize = 128;
/// Icons kept on disk, a few KB each: past that the folder starts again.
const ON_DISK: usize = 1000;
/// More than any icon needs: what is bigger is not one.
pub const MOST: usize = 512 * 1024;
/// Drawn at 16px: twice that for a dense screen.
const SIDE: u32 = 32;

static ICONS: Mutex<Option<HashMap<String, Option<Arc<Image>>>>> = Mutex::new(None);

/// The icon at `href` if it was asked before: `Some(None)` when it could not be had.
pub fn kept(href: &str) -> Option<Option<Arc<Image>>> {
    ICONS.lock().ok()?.as_ref()?.get(href).cloned()
}

fn keep(href: &str, icon: Option<Arc<Image>>) {
    if let Ok(mut icons) = ICONS.lock() {
        let icons = icons.get_or_insert_with(HashMap::new);
        if icons.len() >= KEPT {
            icons.clear();
        }
        icons.insert(href.to_string(), icon);
    }
}

fn folder() -> PathBuf {
    crate::state::state_dir().join("favicons")
}

/// Its file by a hash of its address that stays the same from one build to the next (FNV-1a).
fn file_of(href: &str) -> String {
    let hash = href.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3));
    format!("{hash:016x}")
}

/// How long an icon on disk is taken as it is: a site's new one comes after that.
const FRESH: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 3600);

fn from_disk(href: &str) -> Option<Image> {
    let base = folder().join(file_of(href));
    for (ext, format) in [("png", ImageFormat::Png), ("svg", ImageFormat::Svg)] {
        let path = base.with_extension(ext);
        let fresh = std::fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|at| at.elapsed().ok()).is_some_and(|age| age < FRESH);
        if !fresh {
            continue;
        }
        if let Ok(bytes) = std::fs::read(path) {
            return Some(Image::from_bytes(format, bytes));
        }
    }
    None
}

fn to_disk(href: &str, icon: &Image) {
    let dir = folder();
    if std::fs::read_dir(&dir).is_ok_and(|files| files.count() >= ON_DISK) {
        let _ = std::fs::remove_dir_all(&dir);
    }
    let ext = if icon.format == ImageFormat::Svg { "svg" } else { "png" };
    if std::fs::create_dir_all(&dir).is_ok() {
        let _ = std::fs::write(dir.join(file_of(href)).with_extension(ext), &icon.bytes);
    }
}

/// The icon at `href`: kept, written in the address itself, or had by
/// `fetch` (from the page's Chrome). Blocking: off the UI thread.
pub fn load(href: &str, fetch: impl FnOnce(&str) -> Option<Vec<u8>>) -> Option<Arc<Image>> {
    if let Some(icon) = kept(href) {
        return icon;
    }
    let icon = if let Some(data) = href.strip_prefix("data:") {
        from_data(data).and_then(|b| image(&b))
    } else if let Some(icon) = from_disk(href) {
        Some(icon)
    } else if href.starts_with("http://") || href.starts_with("https://") {
        // Not had now is not kept: a dev server starting, a page still loading, is asked again next time.
        let icon = fetch(href).and_then(|b| image(&b)).map(Arc::new);
        if let Some(icon) = &icon {
            to_disk(href, icon);
            keep(href, Some(icon.clone()));
        }
        return icon;
    } else {
        None
    };
    let icon = icon.map(Arc::new);
    keep(href, icon.clone());
    icon
}

fn from_data(data: &str) -> Option<Vec<u8>> {
    let (head, body) = data.split_once(',')?;
    if head.ends_with(";base64") {
        base64::engine::general_purpose::STANDARD.decode(body.trim()).ok()
    } else {
        Some(percent_decoded(body))
    }
}

fn percent_decoded(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%'
            && let (Some(hi), Some(lo)) = (bytes.get(i + 1).and_then(|&b| hex(b)), bytes.get(i + 2).and_then(|&b| hex(b)))
        {
            out.push((hi * 16 + lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    out
}

/// An SVG as it is, anything else the image crate reads (ICO, PNG, GIF…) as a small PNG.
fn image(bytes: &[u8]) -> Option<Image> {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]).to_ascii_lowercase();
    if head.trim_start().starts_with("<svg") || (head.trim_start().starts_with("<?xml") && head.contains("<svg")) {
        return Some(Image::from_bytes(ImageFormat::Svg, bytes.to_vec()));
    }
    // A small file may say it is huge: what it may take is held to an icon's.
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(1024);
    limits.max_image_height = Some(1024);
    limits.max_alloc = Some(16 * 1024 * 1024);
    reader.limits(limits);
    let picture = reader.decode().ok()?;
    let picture = if picture.width() > SIDE || picture.height() > SIDE { picture.thumbnail(SIDE, SIDE) } else { picture };
    let mut png = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(Image::from_bytes(ImageFormat::Png, png.into_inner()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_from_data_addresses() {
        let svg = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16'%3E%3Crect width='16' height='16'/%3E%3C/svg%3E";
        assert_eq!(load(svg, |_| None).unwrap().format, ImageFormat::Svg);
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(64, 64).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let href = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png.into_inner()));
        let icon = load(&href, |_| None).unwrap();
        assert_eq!(icon.format, ImageFormat::Png);
        assert_eq!(image::load_from_memory(&icon.bytes).unwrap().width(), SIDE);
        assert!(load("data:text/plain,nothing", |_| None).is_none());
        assert!(matches!(kept("data:text/plain,nothing"), Some(None)));
        assert!(load("chrome-error://chromewebdata/", |_| unreachable!()).is_none());
    }
}
