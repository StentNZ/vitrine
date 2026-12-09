use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result};
use image::imageops::FilterType;
use image::{DynamicImage, RgbaImage};

/// Where the thumbnail came from (for logging and tests).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Embedded,
    Rendered,
}

/// Produces a thumbnail no larger than `size` x `size`.
///
/// Prefers the preview image embedded by the slicer; falls back to rendering
/// the geometry when there is none or it cannot be decoded.
///
/// # Errors
/// Fails if the file cannot be read or holds neither a preview nor geometry.
pub fn make(path: &Path, size: u32, force_render: bool) -> Result<(RgbaImage, Source)> {
    let package =
        threemf::Package::open(path).with_context(|| format!("opening {}", path.display()))?;
    from_package(package, size, force_render)
}

/// Like [`make`], for a 3MF file already read into memory (Windows hands
/// thumbnail handlers a stream, not a path).
///
/// # Errors
/// Fails if the data is not a 3MF package or holds neither a preview nor geometry.
pub fn from_bytes(data: Vec<u8>, size: u32, force_render: bool) -> Result<(RgbaImage, Source)> {
    let package = threemf::Package::from_bytes(data).context("opening 3MF data")?;
    from_package(package, size, force_render)
}

fn from_package(
    mut package: threemf::Package,
    size: u32,
    force_render: bool,
) -> Result<(RgbaImage, Source)> {
    if !force_render && let Some(bytes) = package.embedded_thumbnail() {
        match image::load_from_memory(&bytes) {
            Ok(img) => return Ok((fit(img, size), Source::Embedded)),
            Err(e) => log::warn!("embedded thumbnail is unreadable, rendering instead: {e}"),
        }
    }

    let started = Instant::now();
    let scene = package.load_scene().context("reading model geometry")?;
    log::debug!(
        "parsed {} triangles in {:?}",
        scene.triangles.len(),
        started.elapsed()
    );
    let started = Instant::now();
    let img = render::render(&scene, size);
    log::debug!("rendered in {:?}", started.elapsed());
    let img = RgbaImage::from_raw(img.width, img.height, img.pixels)
        .context("renderer produced an invalid buffer")?;
    Ok((img, Source::Rendered))
}

/// Downscales to fit inside `size`, keeping the aspect ratio. Never upscales:
/// the file manager does that better than we would.
fn fit(img: DynamicImage, size: u32) -> RgbaImage {
    if img.width() <= size && img.height() <= size {
        img.into_rgba8()
    } else {
        img.resize(size, size, FilterType::Triangle).into_rgba8()
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write};

    use super::*;

    const MODEL: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<model unit="millimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">
 <resources>
  <basematerials id="1"><base name="Orange" displaycolor="#FF8000"/></basematerials>
  <object id="2" type="model" pid="1" pindex="0"><mesh>
   <vertices><vertex x="0" y="0" z="0"/><vertex x="10" y="0" z="0"/>
             <vertex x="0" y="10" z="0"/><vertex x="0" y="0" z="10"/></vertices>
   <triangles><triangle v1="0" v2="2" v3="1"/><triangle v1="0" v2="1" v3="3"/>
              <triangle v1="0" v2="3" v3="2"/><triangle v1="1" v2="2" v3="3"/></triangles>
  </mesh></object>
 </resources>
 <build><item objectid="2"/></build>
</model>"##;

    const RELS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
 <Relationship Target="/3D/3dmodel.model" Id="rel0" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/>
</Relationships>"#;

    fn write_package(dir: &Path, name: &str, thumbnail: Option<&[u8]>) -> std::path::PathBuf {
        let path = dir.join(name);
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file("_rels/.rels", opts).unwrap();
        zip.write_all(RELS.as_bytes()).unwrap();
        zip.start_file("3D/3dmodel.model", opts).unwrap();
        zip.write_all(MODEL.as_bytes()).unwrap();
        if let Some(png) = thumbnail {
            zip.start_file("Metadata/thumbnail.png", opts).unwrap();
            zip.write_all(png).unwrap();
        }
        zip.finish().unwrap();
        path
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        RgbaImage::from_pixel(w, h, image::Rgba([1, 2, 3, 255]))
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    fn temp_dir(test: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("vitrine-thumbnailer-{test}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn renders_when_no_embedded_preview() {
        let dir = temp_dir("render");
        let path = write_package(&dir, "plain.3mf", None);
        let (img, source) = make(&path, 64, false).unwrap();
        assert_eq!(source, Source::Rendered);
        assert_eq!(img.dimensions(), (64, 64));
        let center = img.get_pixel(32, 40).0;
        assert_eq!(center[3], 255, "model should cover the centre");
        assert!(
            center[0] > center[2],
            "orange material expected: {center:?}"
        );
    }

    #[test]
    fn prefers_embedded_preview_and_keeps_aspect() {
        let dir = temp_dir("embedded");
        let path = write_package(&dir, "slicer.3mf", Some(&png(400, 200)));
        let (img, source) = make(&path, 128, false).unwrap();
        assert_eq!(source, Source::Embedded);
        assert_eq!(img.dimensions(), (128, 64));

        let (_, forced) = make(&path, 128, true).unwrap();
        assert_eq!(forced, Source::Rendered);
    }

    #[test]
    fn corrupt_embedded_preview_falls_back_to_render() {
        let dir = temp_dir("corrupt");
        let path = write_package(&dir, "bad.3mf", Some(b"\x89PNG\r\n\x1a\ngarbage"));
        let (_, source) = make(&path, 32, false).unwrap();
        assert_eq!(source, Source::Rendered);
    }

    #[test]
    fn not_a_zip_is_an_error() {
        let dir = temp_dir("notzip");
        let path = dir.join("fake.3mf");
        std::fs::write(&path, b"solid ascii stl").unwrap();
        assert!(make(&path, 32, false).is_err());
    }

    #[test]
    fn from_bytes_matches_from_file() {
        let dir = temp_dir("bytes");
        let path = write_package(&dir, "mem.3mf", None);
        let (from_file, _) = make(&path, 48, false).unwrap();
        let (from_mem, source) = from_bytes(std::fs::read(&path).unwrap(), 48, false).unwrap();
        assert_eq!(source, Source::Rendered);
        assert_eq!(from_file, from_mem);
        assert!(from_bytes(b"not a zip".to_vec(), 48, false).is_err());
    }
}
