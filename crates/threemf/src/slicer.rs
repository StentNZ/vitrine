//! Colours from slicer project metadata (Bambu Studio / OrcaSlicer).
//!
//! These slicers do not use 3MF materials. Instead:
//! * `Metadata/project_settings.config` (JSON) lists `filament_colour`;
//! * `Metadata/model_settings.config` (XML) assigns an extruder to every build
//!   object (`<object id>` = object id in the root model) and optionally to its
//!   parts (`<part id>` = id of the mesh object the component references), and
//!   marks parts that are not printed geometry (modifiers, negative volumes).

use std::collections::{HashMap, HashSet};

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use crate::model::{Rgba, parse_color};
use crate::package::Package;

const PROJECT_SETTINGS: &str = "Metadata/project_settings.config";
const MODEL_SETTINGS: &str = "Metadata/model_settings.config";
const MAX_CONFIG_BYTES: u64 = 16 << 20;

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct SlicerInfo {
    /// Filament colours; extruder `n` (1-based) uses `filaments[n - 1]`.
    filaments: Vec<Rgba>,
    object_extruder: HashMap<u32, u8>,
    part_extruder: HashMap<u32, u8>,
    /// Mesh ids of modifiers, support blockers/enforcers and negative volumes.
    hidden_parts: HashSet<u32>,
}

impl SlicerInfo {
    /// Reads slicer metadata; returns an empty value (no effect) when absent or broken.
    pub(crate) fn load(package: &mut Package) -> Self {
        let mut info = Self::default();
        if let Ok(json) = package.read_part(PROJECT_SETTINGS, MAX_CONFIG_BYTES) {
            info.filaments = parse_filament_colours(&json);
        }
        if let Ok(xml) = package.read_part(MODEL_SETTINGS, MAX_CONFIG_BYTES) {
            info.parse_model_settings(&xml);
        }
        info
    }

    pub(crate) fn is_hidden(&self, mesh_id: u32) -> bool {
        self.hidden_parts.contains(&mesh_id)
    }

    /// Colour for a triangle with no 3MF material. `paint` is the painted
    /// extruder (`0` = unpainted).
    pub(crate) fn color(&self, root_object: u32, mesh_id: u32, paint: u8) -> Option<Rgba> {
        let extruder = if paint > 0 {
            paint
        } else {
            self.part_extruder
                .get(&mesh_id)
                .or_else(|| self.object_extruder.get(&root_object))
                .copied()
                .unwrap_or(1)
        };
        self.filaments
            .get(usize::from(extruder).checked_sub(1)?)
            .copied()
    }

    fn parse_model_settings(&mut self, xml: &[u8]) {
        enum Scope {
            None,
            Object(u32),
            Part(u32),
        }
        let mut reader = Reader::from_reader(xml);
        let mut buf = Vec::new();
        let mut scope = Scope::None;
        let mut current_object = None;
        loop {
            let (e, is_empty) = match reader.read_event_into(&mut buf) {
                Ok(Event::Start(e)) => (e, false),
                Ok(Event::Empty(e)) => (e, true),
                Ok(Event::End(e)) => {
                    match e.local_name().into_inner() {
                        "part" => scope = current_object.map_or(Scope::None, Scope::Object),
                        "object" => {
                            scope = Scope::None;
                            current_object = None;
                        }
                        _ => {}
                    }
                    buf.clear();
                    continue;
                }
                Ok(Event::Eof) => break,
                Err(e) => {
                    log::debug!("broken {MODEL_SETTINGS}: {e}");
                    break;
                }
                Ok(_) => {
                    buf.clear();
                    continue;
                }
            };
            match e.local_name().into_inner() {
                "object" if !is_empty => {
                    current_object = attr(&e, "id").and_then(|v| v.parse().ok());
                    scope = current_object.map_or(Scope::None, Scope::Object);
                }
                "part" => {
                    if let Some(id) = attr(&e, "id").and_then(|v| v.parse().ok()) {
                        let printed = attr(&e, "subtype").is_none_or(|s| s == "normal_part");
                        if !printed {
                            self.hidden_parts.insert(id);
                        }
                        if !is_empty {
                            scope = Scope::Part(id);
                        }
                    }
                }
                "metadata" if attr(&e, "key").as_deref() == Some("extruder") => {
                    let extruder = attr(&e, "value").and_then(|v| v.parse::<u8>().ok());
                    if let Some(extruder) = extruder.filter(|&x| x > 0) {
                        match scope {
                            Scope::Object(id) => {
                                self.object_extruder.insert(id, extruder);
                            }
                            Scope::Part(id) => {
                                self.part_extruder.insert(id, extruder);
                            }
                            Scope::None => {}
                        }
                    }
                }
                _ => {}
            }
            buf.clear();
        }
    }
}

fn attr(e: &BytesStart<'_>, name: &str) -> Option<String> {
    e.attributes()
        .flatten()
        .find(|a| a.key.local_name().into_inner() == name)
        .map(|a| a.value.into_owned())
}

fn parse_filament_colours(json: &[u8]) -> Vec<Rgba> {
    #[derive(serde::Deserialize)]
    struct ProjectSettings {
        #[serde(default)]
        filament_colour: Vec<String>,
    }
    match serde_json::from_slice::<ProjectSettings>(json) {
        Ok(s) => s
            .filament_colour
            .iter()
            .map(|c| parse_color(c).unwrap_or(crate::DEFAULT_RGBA))
            .collect(),
        Err(e) => {
            log::debug!("broken {PROJECT_SETTINGS}: {e}");
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODEL_SETTINGS_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<config>
  <object id="2">
    <metadata key="name" value="box"/>
    <metadata key="extruder" value="2"/>
    <part id="1" subtype="normal_part">
      <metadata key="extruder" value="3"/>
    </part>
    <part id="5" subtype="normal_part">
      <metadata key="name" value="inherits object extruder"/>
    </part>
    <part id="6" subtype="modifier_part">
      <metadata key="extruder" value="0"/>
    </part>
  </object>
  <object id="4"><metadata key="extruder" value="1"/><part id="3"/></object>
  <plate><metadata key="extruder" value="9"/></plate>
</config>"#;

    fn info() -> SlicerInfo {
        let mut info = SlicerInfo {
            filaments: parse_filament_colours(
                br##"{"filament_colour": ["#FF0000", "#00FF00", "#0000FF"], "other": 1}"##,
            ),
            ..SlicerInfo::default()
        };
        info.parse_model_settings(MODEL_SETTINGS_XML.as_bytes());
        info
    }

    #[test]
    fn parses_project_and_model_settings() {
        let info = info();
        assert_eq!(info.filaments.len(), 3);
        assert_eq!(info.object_extruder, HashMap::from([(2, 2), (4, 1)]));
        assert_eq!(info.part_extruder, HashMap::from([(1, 3)]));
        assert!(info.is_hidden(6));
        assert!(!info.is_hidden(1) && !info.is_hidden(3));
    }

    #[test]
    fn colour_precedence_paint_part_object() {
        let info = info();
        assert_eq!(
            info.color(2, 1, 0),
            Some([0, 0, 255, 255]),
            "part extruder 3"
        );
        assert_eq!(
            info.color(2, 5, 0),
            Some([0, 255, 0, 255]),
            "object extruder 2"
        );
        assert_eq!(info.color(2, 1, 1), Some([255, 0, 0, 255]), "paint wins");
        assert_eq!(
            info.color(99, 99, 0),
            Some([255, 0, 0, 255]),
            "default extruder 1"
        );
        assert_eq!(info.color(2, 1, 7), None, "extruder without filament");
    }

    #[test]
    fn missing_or_broken_metadata_has_no_effect() {
        assert_eq!(parse_filament_colours(b"not json"), Vec::<Rgba>::new());
        assert_eq!(parse_filament_colours(b"{}"), Vec::<Rgba>::new());
        let mut info = SlicerInfo::default();
        info.parse_model_settings(b"<config><object id=\"1\">");
        assert_eq!(info.color(1, 1, 0), None);
    }
}
