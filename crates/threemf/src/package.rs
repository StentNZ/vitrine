//! OPC (Open Packaging Conventions) layer: ZIP access, part names and relationships.

use std::fs::File;
use std::io::{BufReader, Cursor, Read};
use std::path::Path;
use std::sync::Arc;

use quick_xml::Reader;
use quick_xml::events::Event;
use zip::ZipArchive;

use crate::error::{Error, Result};
use crate::limits;

const REL_3DMODEL: &str = "http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel";
const REL_THUMBNAIL: &str =
    "http://schemas.openxmlformats.org/package/2006/relationships/metadata/thumbnail";

/// Renders of the model written by slicers. They win over the package-level
/// thumbnail relationship, which Bambu/MakerWorld points at a marketing photo.
const SLICER_RENDERS: &[&str] = &[
    "Metadata/plate_1.png",   // Bambu Studio / OrcaSlicer: plate 1 render
    "Metadata/thumbnail.png", // PrusaSlicer, Cura, many CAD tools
];

/// Folder for arbitrary attachments (`MakerWorld` cover photos, manuals).
/// Images there rarely show the model, so our own render is preferable.
const AUXILIARIES_DIR: &str = "auxiliaries/";

#[derive(Debug, Clone)]
struct Relationship {
    target: String,
    kind: String,
}

/// An opened 3MF package.
///
/// The compressed file is held in memory, so cloning is cheap and clones can
/// read different parts on different threads.
#[derive(Clone)]
pub struct Package {
    zip: ZipArchive<Cursor<Arc<[u8]>>>,
}

impl std::fmt::Debug for Package {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Package")
            .field("entries", &self.zip.len())
            .finish()
    }
}

impl Package {
    /// Opens a 3MF file from disk.
    ///
    /// # Errors
    /// Fails if the file cannot be read, is too large, or is not a ZIP archive.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let file = File::open(path)?;
        let mut data = Vec::new();
        file.take(limits::MAX_PACKAGE_BYTES + 1)
            .read_to_end(&mut data)?;
        if data.len() as u64 > limits::MAX_PACKAGE_BYTES {
            return Err(Error::LimitExceeded("file size"));
        }
        Self::from_bytes(data)
    }

    /// Opens a package from the bytes of a 3MF file.
    ///
    /// # Errors
    /// Fails if the data is not a ZIP archive.
    pub fn from_bytes(data: impl Into<Arc<[u8]>>) -> Result<Self> {
        Ok(Self {
            zip: ZipArchive::new(Cursor::new(data.into()))?,
        })
    }

    /// Returns the bytes of the preview image embedded by the authoring tool, if any.
    ///
    /// This never fails: a broken or missing thumbnail simply yields `None`,
    /// so callers can fall back to rendering the geometry.
    pub fn embedded_thumbnail(&mut self) -> Option<Vec<u8>> {
        let from_rels = self
            .root_relationships()
            .into_iter()
            .filter(|r| r.kind == REL_THUMBNAIL)
            .map(|r| r.target)
            .filter(|t| !t.to_ascii_lowercase().starts_with(AUXILIARIES_DIR));
        let candidates: Vec<String> = SLICER_RENDERS
            .iter()
            .map(|s| (*s).to_owned())
            .chain(from_rels)
            .collect();

        candidates.iter().find_map(|name| {
            let data = self.read_part(name, limits::MAX_THUMBNAIL_BYTES).ok()?;
            looks_like_image(&data).then_some(data)
        })
    }

    /// Name of the root 3D model part (without leading slash).
    pub(crate) fn root_model_part(&mut self) -> Result<String> {
        if let Some(rel) = self
            .root_relationships()
            .into_iter()
            .find(|r| r.kind == REL_3DMODEL)
            && self.find_entry(&rel.target).is_some()
        {
            return Ok(rel.target);
        }
        // Fallbacks for packages with broken or missing relationships.
        if let Some(name) = self.find_entry("3D/3dmodel.model") {
            return Ok(name);
        }
        self.entry_names()
            .find(|n| {
                n.get(..3).is_some_and(|d| d.eq_ignore_ascii_case("3d/"))
                    && Path::new(n)
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("model"))
            })
            .ok_or_else(|| Error::MissingPart("3D/3dmodel.model".into()))
    }

    /// Opens a part for streaming, capped at `limit` uncompressed bytes.
    pub(crate) fn open_part(
        &mut self,
        name: &str,
        limit: u64,
    ) -> Result<BufReader<impl Read + '_>> {
        let entry = self
            .find_entry(name)
            .ok_or_else(|| Error::MissingPart(name.to_owned()))?;
        let file = self.zip.by_name(&entry)?;
        Ok(BufReader::with_capacity(64 * 1024, file.take(limit)))
    }

    pub(crate) fn read_part(&mut self, name: &str, limit: u64) -> Result<Vec<u8>> {
        let mut data = Vec::new();
        self.open_part(name, limit + 1)?.read_to_end(&mut data)?;
        if data.len() as u64 > limit {
            return Err(Error::LimitExceeded("part size"));
        }
        Ok(data)
    }

    /// Resolves a part name to the actual ZIP entry name. OPC part names are
    /// case-insensitive, so fall back to a case-insensitive match.
    fn find_entry(&self, name: &str) -> Option<String> {
        let name = normalize_part_name(name);
        if self.zip.index_for_name(&name).is_some() {
            return Some(name);
        }
        self.entry_names().find(|n| n.eq_ignore_ascii_case(&name))
    }

    fn entry_names(&self) -> impl Iterator<Item = String> + '_ {
        self.zip
            .file_names()
            .filter_map(|n| n.ok().map(std::borrow::Cow::into_owned))
    }

    fn root_relationships(&mut self) -> Vec<Relationship> {
        match self.read_part("_rels/.rels", limits::MAX_RELS_BYTES) {
            Ok(data) => parse_relationships(&data),
            Err(e) => {
                log::debug!("no usable _rels/.rels: {e}");
                Vec::new()
            }
        }
    }
}

/// Converts an OPC part name (`/3D/3dmodel.model`, possibly percent-encoded) to a ZIP entry name.
pub(crate) fn normalize_part_name(name: &str) -> String {
    percent_decode(name.trim().trim_start_matches('/')).replace('\\', "/")
}

fn percent_decode(s: &str) -> String {
    if !s.contains('%') {
        return s.to_owned();
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hex) = s.get(i + 1..i + 3)
            && let Ok(b) = u8::from_str_radix(hex, 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_relationships(data: &[u8]) -> Vec<Relationship> {
    let mut reader = Reader::from_reader(data);
    let mut buf = Vec::new();
    let mut rels = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e) | Event::Empty(e))
                if e.local_name().into_inner() == "Relationship" =>
            {
                let mut target = None;
                let mut kind = None;
                for attr in e.attributes().flatten() {
                    let value = attr.value.into_owned();
                    match attr.key.local_name().into_inner() {
                        "Target" => target = Some(value),
                        "Type" => kind = Some(value),
                        _ => {}
                    }
                }
                if let (Some(target), Some(kind)) = (target, kind) {
                    rels.push(Relationship {
                        target: normalize_part_name(&target),
                        kind,
                    });
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                log::debug!("broken relationships part: {e}");
                break;
            }
            Ok(_) => {}
        }
        buf.clear();
    }
    rels
}

fn looks_like_image(data: &[u8]) -> bool {
    data.starts_with(b"\x89PNG\r\n\x1a\n") || data.starts_with(&[0xFF, 0xD8, 0xFF])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn part_names_are_normalized() {
        assert_eq!(normalize_part_name("/3D/3dmodel.model"), "3D/3dmodel.model");
        assert_eq!(
            normalize_part_name("/3D/Objects/my%20part.model"),
            "3D/Objects/my part.model"
        );
        assert_eq!(normalize_part_name("bad%zzname"), "bad%zzname");
    }

    #[test]
    fn relationships_are_parsed() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
 <Relationship Target="/3D/3dmodel.model" Id="rel-1" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/>
 <Relationship Target="/Metadata/plate_1.png" Id="rel-2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/thumbnail"/>
</Relationships>"#;
        let rels = parse_relationships(xml);
        assert_eq!(rels.len(), 2);
        assert_eq!(rels[0].target, "3D/3dmodel.model");
        assert_eq!(rels[0].kind, REL_3DMODEL);
        assert_eq!(rels[1].target, "Metadata/plate_1.png");
    }
}
