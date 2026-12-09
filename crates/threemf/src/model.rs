//! Streaming parser for a single 3D model part (`*.model` XML).
//!
//! Only what is needed for display is kept: meshes, components, build items and
//! colours from `<basematerials>` / `<m:colorgroup>`. Unknown elements and
//! extensions are skipped. Element and attribute names are matched by local name,
//! so namespace prefixes chosen by different writers do not matter.

use std::collections::HashMap;
use std::io::BufRead;
use std::sync::atomic::{AtomicUsize, Ordering};

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use crate::error::{Error, Result};
use crate::limits;
use crate::paint;
use crate::transform::Transform;

/// sRGB colour with straight alpha.
pub type Rgba = [u8; 4];

#[derive(Debug, Default)]
pub(crate) struct Mesh {
    pub vertices: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
    /// Per-triangle colour, `None` when the file assigns no material.
    pub colors: Vec<Option<Rgba>>,
    /// Per-triangle painted extruder (`0` = unpainted). Empty when nothing is
    /// painted, otherwise as long as `triangles`.
    pub paint: Vec<u8>,
}

#[derive(Debug)]
pub(crate) struct Component {
    pub object_id: u32,
    /// Part containing the referenced object (production extension `p:path`).
    pub path: Option<String>,
    pub transform: Transform,
}

#[derive(Debug)]
pub(crate) enum Object {
    Mesh(Mesh),
    Components(Vec<Component>),
}

/// `<build><item>`; same shape as a component.
pub(crate) type Item = Component;

#[derive(Debug)]
pub(crate) struct ModelPart {
    /// Multiplier converting the part's unit to millimetres.
    pub unit_scale: f32,
    pub objects: HashMap<u32, Object>,
    pub build: Vec<Item>,
}

/// Counts parsed vertices and triangles across all parts of a package.
/// Shared between threads parsing different parts.
#[derive(Debug, Default)]
pub(crate) struct ParseBudget {
    used: AtomicUsize,
}

impl ParseBudget {
    /// Charges a whole mesh element at once to keep the atomic off the hot path.
    fn take(&self, n: usize) -> Result<()> {
        if self.used.fetch_add(n, Ordering::Relaxed) + n > limits::MAX_PARSED_ELEMENTS {
            return Err(Error::LimitExceeded("too many vertices/triangles"));
        }
        Ok(())
    }
}

struct ObjectBuilder {
    id: u32,
    pid: Option<u32>,
    pindex: Option<u32>,
    mesh: Option<Mesh>,
    components: Vec<Component>,
}

struct Parser<'a> {
    part: &'a str,
    budget: &'a ParseBudget,
    /// Elements parsed but not yet charged to `budget`.
    pending: usize,
    unit_scale: f32,
    /// Property groups (base materials and colour groups share one id space).
    materials: HashMap<u32, Vec<Rgba>>,
    group: Option<(u32, Vec<Rgba>)>,
    object: Option<ObjectBuilder>,
    objects: HashMap<u32, Object>,
    build: Vec<Item>,
}

/// Parses one model part from `reader`. `part` is used for error messages and as
/// the default path of components.
pub(crate) fn parse_model<R: BufRead>(
    reader: R,
    part: &str,
    budget: &ParseBudget,
) -> Result<ModelPart> {
    let mut xml = Reader::from_reader(reader);
    let mut buf = Vec::with_capacity(1024);
    let mut p = Parser {
        part,
        budget,
        pending: 0,
        unit_scale: 1.0,
        materials: HashMap::new(),
        group: None,
        object: None,
        objects: HashMap::new(),
        build: Vec::new(),
    };

    loop {
        let event = xml.read_event_into(&mut buf).map_err(|source| Error::Xml {
            part: part.to_owned(),
            source,
        })?;
        match event {
            Event::Start(e) => p.start(&e)?,
            Event::Empty(e) => {
                p.start(&e)?;
                p.end(e.local_name().into_inner());
            }
            Event::End(e) => p.end(e.local_name().into_inner()),
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    Ok(ModelPart {
        unit_scale: p.unit_scale,
        objects: p.objects,
        build: p.build,
    })
}

impl Parser<'_> {
    fn malformed(&self, msg: impl Into<String>) -> Error {
        Error::Malformed {
            part: self.part.to_owned(),
            msg: msg.into(),
        }
    }

    fn start(&mut self, e: &BytesStart<'_>) -> Result<()> {
        match e.local_name().into_inner() {
            "model" => {
                if let Some(unit) = attr_str(e, "unit") {
                    self.unit_scale = unit_to_mm(&unit);
                }
            }
            "basematerials" | "colorgroup" => {
                let id = self.required_u32(e, "id")?;
                self.group = Some((id, Vec::new()));
            }
            "base" => self.push_group_color(e, "displaycolor"),
            "color" => self.push_group_color(e, "color"),
            "object" => {
                self.object = Some(ObjectBuilder {
                    id: self.required_u32(e, "id")?,
                    pid: self.optional_u32(e, "pid")?,
                    pindex: self.optional_u32(e, "pindex")?,
                    mesh: None,
                    components: Vec::new(),
                });
            }
            "mesh" => {
                if let Some(obj) = &mut self.object {
                    obj.mesh = Some(Mesh::default());
                }
            }
            "vertex" => self.vertex(e)?,
            "triangle" => self.triangle(e)?,
            "component" => {
                let component = self.component(e)?;
                if let Some(obj) = &mut self.object {
                    obj.components.push(component);
                }
            }
            "item" => {
                let item = self.component(e)?;
                self.build.push(item);
            }
            _ => {}
        }
        Ok(())
    }

    fn end(&mut self, name: &str) {
        match name {
            "basematerials" | "colorgroup" => {
                if let Some((id, colors)) = self.group.take() {
                    self.materials.insert(id, colors);
                }
            }
            "object" => {
                if let Some(obj) = self.object.take() {
                    let object = match obj.mesh {
                        Some(mesh) => Object::Mesh(mesh),
                        None => Object::Components(obj.components),
                    };
                    self.objects.insert(obj.id, object);
                }
            }
            _ => {}
        }
    }

    fn charge(&mut self) -> Result<()> {
        const BATCH: usize = 4096;
        self.pending += 1;
        if self.pending == BATCH {
            self.pending = 0;
            self.budget.take(BATCH)?;
        }
        Ok(())
    }

    fn push_group_color(&mut self, e: &BytesStart<'_>, attr: &str) {
        if let Some((_, colors)) = &mut self.group {
            // A bad colour must not shift the indices of the following ones.
            let color = attr_str(e, attr)
                .and_then(|s| parse_color(&s))
                .unwrap_or(DEFAULT_RGBA);
            colors.push(color);
        }
    }

    fn vertex(&mut self, e: &BytesStart<'_>) -> Result<()> {
        let Some(mesh) = self.object.as_mut().and_then(|o| o.mesh.as_mut()) else {
            return Ok(());
        };
        let (mut x, mut y, mut z) = (None, None, None);
        for attr in e.attributes().with_checks(false).flatten() {
            let slot = match attr.key.local_name().into_inner() {
                "x" => &mut x,
                "y" => &mut y,
                "z" => &mut z,
                _ => continue,
            };
            *slot = parse_num::<f32>(&attr.value).filter(|v| v.is_finite());
        }
        let (Some(x), Some(y), Some(z)) = (x, y, z) else {
            return Err(self.malformed("vertex with missing or invalid coordinates"));
        };
        mesh.vertices.push([x, y, z]);
        self.charge()
    }

    fn triangle(&mut self, e: &BytesStart<'_>) -> Result<()> {
        let (mut v1, mut v2, mut v3, mut pid, mut p1) = (None, None, None, None, None);
        let mut paint = 0;
        for attr in e.attributes().with_checks(false).flatten() {
            let slot = match attr.key.local_name().into_inner() {
                // Bambu/Orca and PrusaSlicer multi-material painting.
                "paint_color" | "mmu_segmentation" => {
                    paint = paint::dominant_state(&attr.value);
                    continue;
                }
                "v1" => &mut v1,
                "v2" => &mut v2,
                "v3" => &mut v3,
                "pid" => &mut pid,
                "p1" => &mut p1,
                _ => continue,
            };
            *slot = parse_num::<u32>(&attr.value);
        }

        let Some(obj) = self.object.as_mut() else {
            return Ok(());
        };
        let Some(mesh) = obj.mesh.as_mut() else {
            return Ok(());
        };
        let n = mesh.vertices.len();
        let indices = match (v1, v2, v3) {
            (Some(a), Some(b), Some(c)) if [a, b, c].iter().all(|&i| (i as usize) < n) => [a, b, c],
            _ => {
                return Err(Error::Malformed {
                    part: self.part.to_owned(),
                    msg: format!("triangle references a vertex outside 0..{n}"),
                });
            }
        };

        // Triangle-level properties override the object defaults.
        let (pid, index) = match pid {
            Some(pid) => (Some(pid), p1.or(obj.pindex)),
            None => (obj.pid, p1.or(obj.pindex)),
        };
        let color = pid
            .zip(index)
            .and_then(|(pid, idx)| self.materials.get(&pid)?.get(idx as usize).copied());

        if paint != 0 && mesh.paint.is_empty() {
            mesh.paint.resize(mesh.triangles.len(), 0);
        }
        mesh.triangles.push(indices);
        mesh.colors.push(color);
        if !mesh.paint.is_empty() {
            mesh.paint.push(paint);
        }
        self.charge()
    }

    fn component(&self, e: &BytesStart<'_>) -> Result<Component> {
        let object_id = self.required_u32(e, "objectid")?;
        let transform = match attr_str(e, "transform") {
            Some(s) => Transform::parse(&s).ok_or_else(|| self.malformed("invalid transform"))?,
            None => Transform::IDENTITY,
        };
        let path = attr_str(e, "path").map(|p| crate::package::normalize_part_name(&p));
        Ok(Component {
            object_id,
            path,
            transform,
        })
    }

    fn required_u32(&self, e: &BytesStart<'_>, name: &str) -> Result<u32> {
        self.optional_u32(e, name)?.ok_or_else(|| {
            self.malformed(format!(
                "<{}> without {}",
                e.local_name().into_inner(),
                name
            ))
        })
    }

    fn optional_u32(&self, e: &BytesStart<'_>, name: &str) -> Result<Option<u32>> {
        match attr_str(e, name) {
            None => Ok(None),
            Some(s) => s
                .trim()
                .parse()
                .map(Some)
                .map_err(|_| self.malformed(format!("invalid number {s:?}"))),
        }
    }
}

/// Colour used when the file does not specify one (or specifies garbage).
pub const DEFAULT_RGBA: Rgba = [0xB4, 0xB8, 0xBE, 0xFF];

fn attr_str(e: &BytesStart<'_>, name: &str) -> Option<String> {
    e.attributes()
        .with_checks(false)
        .flatten()
        .find(|a| a.key.local_name().into_inner() == name)
        .map(|a| a.value.into_owned())
}

fn parse_num<T: std::str::FromStr>(raw: &str) -> Option<T> {
    raw.trim().parse().ok()
}

/// Parses `#RRGGBB` or `#RRGGBBAA`.
pub(crate) fn parse_color(s: &str) -> Option<Rgba> {
    let hex = s.trim().strip_prefix('#')?;
    if !matches!(hex.len(), 6 | 8) || !hex.is_ascii() {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    let alpha = if hex.len() == 8 { byte(6)? } else { 0xFF };
    Some([byte(0)?, byte(2)?, byte(4)?, alpha])
}

fn unit_to_mm(unit: &str) -> f32 {
    match unit {
        "micron" => 0.001,
        "centimeter" => 10.0,
        "inch" => 25.4,
        "foot" => 304.8,
        "meter" => 1000.0,
        _ => 1.0, // "millimeter" and anything unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(xml: &str) -> Result<ModelPart> {
        parse_model(xml.as_bytes(), "3D/3dmodel.model", &ParseBudget::default())
    }

    const CUBE_ISH: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<model unit="centimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02"
       xmlns:m="http://schemas.microsoft.com/3dmanufacturing/material/2015/02">
  <resources>
    <basematerials id="1">
      <base name="Red" displaycolor="#FF0000"/>
      <base name="Broken" displaycolor="nope"/>
      <base name="Blue" displaycolor="#0000FF80"/>
    </basematerials>
    <m:colorgroup id="5"><m:color color="#00FF00"/></m:colorgroup>
    <object id="2" type="model" pid="1" pindex="0">
      <mesh>
        <vertices>
          <vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/>
          <vertex x="0" y="1" z="0"/><vertex x="0" y="0" z="1"/>
        </vertices>
        <triangles>
          <triangle v1="0" v2="2" v3="1"/>
          <triangle v1="0" v2="1" v3="3" p1="2"/>
          <triangle v1="0" v2="3" v3="2" pid="5" p1="0"/>
          <triangle v1="1" v2="2" v3="3" pid="99" p1="0"/>
        </triangles>
      </mesh>
    </object>
    <object id="3"><components><component objectid="2" transform="1 0 0 0 1 0 0 0 1 5 0 0"/></components></object>
  </resources>
  <build><item objectid="3"/></build>
</model>"##;

    #[test]
    fn parses_mesh_materials_components_and_build() {
        let part = parse(CUBE_ISH).unwrap();
        assert!((part.unit_scale - 10.0).abs() < f32::EPSILON);
        assert_eq!(part.build.len(), 1);
        assert_eq!(part.build[0].object_id, 3);

        let Some(Object::Mesh(mesh)) = part.objects.get(&2) else {
            panic!("no mesh")
        };
        assert_eq!(mesh.vertices.len(), 4);
        assert_eq!(mesh.triangles[0], [0, 2, 1]);
        assert_eq!(
            mesh.colors,
            [
                Some([255, 0, 0, 255]),  // object default pid/pindex
                Some([0, 0, 255, 0x80]), // p1 override; index survives the broken entry
                Some([0, 255, 0, 255]),  // colour group
                None,                    // unknown pid
            ]
        );

        let Some(Object::Components(c)) = part.objects.get(&3) else {
            panic!("no components")
        };
        assert_eq!(c[0].object_id, 2);
        assert_eq!(c[0].transform.apply([0.0; 3]), [5.0, 0.0, 0.0]);
    }

    #[test]
    fn rejects_out_of_range_vertex_index() {
        let xml = r#"<model><resources><object id="1"><mesh><vertices>
            <vertex x="0" y="0" z="0"/></vertices><triangles>
            <triangle v1="0" v2="0" v3="7"/></triangles></mesh></object></resources></model>"#;
        assert!(matches!(parse(xml), Err(Error::Malformed { .. })));
    }

    #[test]
    fn rejects_non_finite_vertex() {
        let xml = r#"<model><resources><object id="1"><mesh><vertices>
            <vertex x="inf" y="0" z="0"/></vertices></mesh></object></resources></model>"#;
        assert!(matches!(parse(xml), Err(Error::Malformed { .. })));
    }

    #[test]
    fn reports_xml_errors() {
        assert!(matches!(
            parse("<model><resources></model>"),
            Err(Error::Xml { .. })
        ));
    }

    #[test]
    fn colors() {
        assert_eq!(parse_color("#102030"), Some([0x10, 0x20, 0x30, 0xFF]));
        assert_eq!(parse_color("#10203040"), Some([0x10, 0x20, 0x30, 0x40]));
        assert_eq!(parse_color("102030"), None);
        assert_eq!(parse_color("#1020"), None);
        assert_eq!(parse_color("#ééé"), None);
    }
}
