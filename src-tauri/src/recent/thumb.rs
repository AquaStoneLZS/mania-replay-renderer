//! Background thumbnails for the recent-replay cards.

use crate::beatmap_resources::{self, SetFiles};
use image::imageops::FilterType;
use std::path::Path;

/// JPEG quality of the thumbnails.
const JPEG_QUALITY: u8 = 80;

/// A JPEG of the chart's background image scaled to fit `max_width`
/// (aspect kept); `Ok(None)` when the chart names no readable background.
pub fn render(chart: &Path, files: &SetFiles, max_width: u32) -> Result<Option<Vec<u8>>, String> {
    let bytes = std::fs::read(chart).map_err(|e| format!("cannot read chart {}: {e}", chart.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    let Some(background) = beatmap_resources::collect(&text, files).background else {
        return Ok(None);
    };
    // lazer stores files by hash without an extension, so the format is
    // always guessed from the bytes, never from the name.
    let Ok(image_bytes) = std::fs::read(&background.path) else { return Ok(None) };
    let Ok(image) = image::load_from_memory(&image_bytes) else { return Ok(None) };
    let (width, height) = (image.width(), image.height());
    if width == 0 || height == 0 {
        return Ok(None);
    }
    let image = if width > max_width.max(1) {
        let new_width = max_width.max(1);
        let new_height = ((u64::from(height) * u64::from(new_width) + u64::from(width) / 2) / u64::from(width)).max(1);
        image.resize_exact(new_width, new_height as u32, FilterType::Triangle)
    } else {
        image
    };
    let rgb = image.to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY)
        .encode_image(&rgb)
        .map_err(|e| format!("thumbnail encode: {e}"))?;
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A fresh scratch folder under the system temp dir, removed on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("osr-thumb-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write_png(path: &Path, width: u32, height: u32) {
        let img = image::RgbaImage::from_fn(width, height, |x, y| image::Rgba([(x % 256) as u8, (y % 256) as u8, 128, 255]));
        img.save_with_format(path, image::ImageFormat::Png).unwrap();
    }

    fn write_chart(path: &Path, background: &str) {
        std::fs::write(
            path,
            format!("osu file format v14\n\n[General]\nMode: 3\n\n[Events]\n0,0,\"{background}\",0,0\n"),
        )
        .unwrap();
    }

    fn decode(jpeg: &[u8]) -> image::DynamicImage {
        assert_eq!(image::guess_format(jpeg).unwrap(), image::ImageFormat::Jpeg);
        image::load_from_memory(jpeg).unwrap()
    }

    #[test]
    fn folder_background_is_downscaled_keeping_aspect() {
        let dir = TempDir::new("folder");
        write_png(&dir.0.join("bg.png"), 1000, 500);
        let chart = dir.0.join("map.osu");
        write_chart(&chart, "bg.png");
        let jpeg = render(&chart, &SetFiles::Folder(dir.0.clone()), 480).unwrap().expect("thumbnail");
        let img = decode(&jpeg);
        assert_eq!((img.width(), img.height()), (480, 240));
    }

    #[test]
    fn small_background_is_not_upscaled() {
        let dir = TempDir::new("small");
        write_png(&dir.0.join("bg.png"), 300, 200);
        let chart = dir.0.join("map.osu");
        write_chart(&chart, "bg.png");
        let img = decode(&render(&chart, &SetFiles::Folder(dir.0.clone()), 480).unwrap().unwrap());
        assert_eq!((img.width(), img.height()), (300, 200));
    }

    #[test]
    fn stored_background_without_extension_is_decoded_by_content() {
        let dir = TempDir::new("stored");
        // lazer-style hash-named file holding a PNG under a ".jpg" name.
        let stored = dir.0.join("0123abcd");
        write_png(&stored, 960, 540);
        let chart = dir.0.join("chart-hash");
        write_chart(&chart, "BG.jpg");
        let files = SetFiles::Stored(vec![("bg.jpg".into(), stored)]);
        let img = decode(&render(&chart, &files, 480).unwrap().unwrap());
        assert_eq!((img.width(), img.height()), (480, 270));
    }

    #[test]
    fn missing_or_unreadable_background_is_none() {
        let dir = TempDir::new("missing");
        let chart = dir.0.join("map.osu");
        let folder = SetFiles::Folder(dir.0.clone());
        // No background line at all.
        std::fs::write(&chart, "osu file format v14\n\n[General]\nMode: 3\n").unwrap();
        assert_eq!(render(&chart, &folder, 480).unwrap(), None);
        // Named but absent.
        write_chart(&chart, "gone.jpg");
        assert_eq!(render(&chart, &folder, 480).unwrap(), None);
        // Present but not an image.
        std::fs::write(dir.0.join("bad.jpg"), b"not an image").unwrap();
        write_chart(&chart, "bad.jpg");
        assert_eq!(render(&chart, &folder, 480).unwrap(), None);
        // A stored set that does not hold the name.
        write_chart(&chart, "bg.jpg");
        assert_eq!(render(&chart, &SetFiles::Stored(Vec::new()), 480).unwrap(), None);
    }

    #[test]
    fn unreadable_chart_is_an_error() {
        let dir = TempDir::new("nochart");
        assert!(render(&dir.0.join("absent.osu"), &SetFiles::Folder(dir.0.clone()), 480).is_err());
    }

    /// Timing on a real chart: `RECENT_THUMB_CHART=<path to .osu> cargo test
    /// ... real_chart_timing -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_chart_timing() {
        let chart = PathBuf::from(std::env::var("RECENT_THUMB_CHART").expect("RECENT_THUMB_CHART"));
        let files = SetFiles::Folder(chart.parent().unwrap().to_path_buf());
        for _ in 0..3 {
            let start = std::time::Instant::now();
            let jpeg = render(&chart, &files, 480).unwrap();
            println!(
                "render: {:?}, {} bytes",
                start.elapsed(),
                jpeg.as_ref().map_or(0, Vec::len)
            );
        }
    }
}
