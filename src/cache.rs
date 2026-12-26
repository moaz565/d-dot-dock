use crate::render::BgraImage;
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

const CACHE_MAGIC: &[u8; 4] = b"PDI1";
const MAX_CACHE_FILES: usize = 64;

pub fn cache_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("PersonalDock").join("cache")
}

fn cache_key(source: &str, icon_override: &str, size_px: u32) -> String {
    let mut h = DefaultHasher::new();
    source.hash(&mut h);
    icon_override.hash(&mut h);
    size_px.hash(&mut h);

    // Include file mtime when the target or override is a local file path.
    let mtime_path = if !icon_override.is_empty() {
        Path::new(icon_override)
    } else {
        Path::new(source)
    };
    if let Ok(meta) = fs::metadata(mtime_path)
        && let Ok(mod_t) = meta.modified()
    {
        mod_t.hash(&mut h);
        meta.len().hash(&mut h);
    }

    format!("{:016x}.pdi", h.finish())
}

pub fn load_cached_icon(source: &str, icon_override: &str, size_px: u32) -> Option<BgraImage> {
    let path = cache_dir().join(cache_key(source, icon_override, size_px));
    let bytes = fs::read(path).ok()?;
    if bytes.len() < 12 || &bytes[0..4] != CACHE_MAGIC {
        return None;
    }
    let w = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    let h = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    let expected = 12usize.checked_add((w as usize).checked_mul(h as usize)?.checked_mul(4)?)?;
    if bytes.len() != expected || w == 0 || h == 0 {
        return None;
    }
    Some(BgraImage {
        width: w,
        height: h,
        pixels: bytes[12..].to_vec(),
    })
}

pub fn save_cached_icon(source: &str, icon_override: &str, size_px: u32, img: &BgraImage) {
    let dir = cache_dir();
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = dir.join(cache_key(source, icon_override, size_px));
    let mut buf = Vec::with_capacity(12 + img.pixels.len());
    buf.extend_from_slice(CACHE_MAGIC);
    buf.extend_from_slice(&img.width.to_le_bytes());
    buf.extend_from_slice(&img.height.to_le_bytes());
    buf.extend_from_slice(&img.pixels);
    let _ = fs::write(path, buf);
    prune_cache_dir(&dir);
}

fn prune_cache_dir(dir: &Path) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) != Some("pdi") {
                return None;
            }
            let t = e.metadata().ok()?.modified().ok()?;
            Some((t, p))
        })
        .collect();
    if files.len() <= MAX_CACHE_FILES {
        return;
    }
    files.sort_by_key(|(t, _)| *t);
    let remove_count = files.len() - MAX_CACHE_FILES;
    for (_, p) in files.into_iter().take(remove_count) {
        let _ = fs::remove_file(p);
    }
}

/// Copies a replacement icon image (PNG/ICO/TIF) into `%APPDATA%\PersonalDock\icons\`.
pub fn store_icon_copy(src: &Path, pin_id: &str) -> std::io::Result<PathBuf> {
    let dir = crate::config::icons_store_dir();
    fs::create_dir_all(&dir)?;
    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("png")
        .to_ascii_lowercase();
    let safe_id: String = pin_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let dest = dir.join(format!(
        "{}_{}.{}",
        if safe_id.is_empty() { "icon" } else { &safe_id },
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        ext
    ));
    fs::copy(src, &dest)?;
    Ok(dest)
}

pub fn is_supported_icon_image(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref(),
        Some("png") | Some("ico") | Some("tif") | Some("tiff")
    )
}
