//! Integration tests on synthetic packages shaped like real slicer output.
#![allow(clippy::unwrap_used)] // test helpers

use std::io::{Cursor, Write};

use threemf::{DEFAULT_RGBA, Error, Package};

const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in entries {
        w.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        w.write_all(data).unwrap();
    }
    w.finish().unwrap().into_inner()
}

fn rels(extra: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
 <Relationship Target="/3D/3dmodel.model" Id="rel0" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/>
 {extra}
</Relationships>"#
    )
}

/// One triangle mesh in its own part, like Bambu's `3D/Objects/object_N.model`.
fn object_part(color: Option<&str>) -> String {
    let (materials, pid) = match color {
        Some(c) => (
            format!(r#"<basematerials id="9"><base name="c" displaycolor="{c}"/></basematerials>"#),
            r#" pid="9" pindex="0""#,
        ),
        None => (String::new(), ""),
    };
    format!(
        r#"<model unit="millimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">
 <resources>{materials}
  <object id="1" type="model"{pid}><mesh>
   <vertices><vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/><vertex x="0" y="1" z="0"/></vertices>
   <triangles><triangle v1="0" v2="1" v3="2"/></triangles>
  </mesh></object>
 </resources><build/></model>"#
    )
}

const ROOT_WITH_COMPONENTS: &str = r#"<model unit="millimeter"
  xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02"
  xmlns:p="http://schemas.microsoft.com/3dmanufacturing/production/2015/06">
 <resources>
  <object id="10" type="model"><components>
   <component p:path="/3D/Objects/a.model" objectid="1"/>
   <component p:path="/3D/Objects/b.model" objectid="1" transform="1 0 0 0 1 0 0 0 1 0 0 5"/>
  </components></object>
  <object id="11" type="model"><components>
   <component p:path="/3D/Objects/c.model" objectid="1" transform="-1 0 0 0 1 0 0 0 1 0 0 0"/>
  </components></object>
 </resources>
 <build>
  <item objectid="10" transform="1 0 0 0 1 0 0 0 1 100 0 0"/>
  <item objectid="11"/>
 </build>
</model>"#;

#[test]
fn multi_part_project_is_flattened() {
    let rels = rels("");
    let a = object_part(Some("#FF0000"));
    let b = object_part(None);
    let c = object_part(Some("#00FF00"));
    let data = zip(&[
        ("_rels/.rels", rels.as_bytes()),
        ("3D/3dmodel.model", ROOT_WITH_COMPONENTS.as_bytes()),
        ("3D/Objects/a.model", a.as_bytes()),
        ("3D/Objects/b.model", b.as_bytes()),
        ("3D/Objects/c.model", c.as_bytes()),
    ]);
    let scene = Package::from_bytes(data).unwrap().load_scene().unwrap();

    assert_eq!(scene.triangles.len(), 3);
    assert_eq!(
        scene.colors,
        [[255, 0, 0, 255], DEFAULT_RGBA, [0, 255, 0, 255]]
    );
    // Item transform applied after the component transform.
    assert_eq!(scene.positions[3], [100.0, 0.0, 5.0]);
    let (min, max) = scene.bounds().unwrap();
    assert_eq!(min, [-1.0, 0.0, 0.0]);
    assert_eq!(max, [101.0, 1.0, 5.0]);
    // Mirrored instance keeps its winding consistent: indices of the third triangle swapped.
    assert_eq!(scene.triangles[2], [6, 8, 7]);
}

#[test]
fn broken_item_does_not_hide_the_rest() {
    let rels = rels("");
    let a = object_part(None);
    let data = zip(&[
        ("_rels/.rels", rels.as_bytes()),
        ("3D/3dmodel.model", ROOT_WITH_COMPONENTS.as_bytes()),
        ("3D/Objects/a.model", a.as_bytes()),
        // b.model and c.model missing
    ]);
    let scene = Package::from_bytes(data).unwrap().load_scene().unwrap();
    assert_eq!(scene.triangles.len(), 1, "only the part that exists");
}

#[test]
fn package_without_geometry_reports_it() {
    let rels = rels("");
    let empty = "<model><resources/><build/></model>";
    let data = zip(&[
        ("_rels/.rels", rels.as_bytes()),
        ("3D/3dmodel.model", empty.as_bytes()),
    ]);
    let err = Package::from_bytes(data).unwrap().load_scene().unwrap_err();
    assert!(matches!(err, Error::NoGeometry), "{err}");
}

#[test]
fn missing_rels_falls_back_to_default_model_location() {
    let a = object_part(None);
    let root = r#"<model><resources><object id="1"><components>
        <component objectid="1" path="/3D/Objects/a.model"/></components></object></resources>
        <build><item objectid="1"/></build></model>"#;
    let data = zip(&[
        ("3d/3DModel.model", root.as_bytes()),
        ("3D/Objects/a.model", a.as_bytes()),
    ]);
    let scene = Package::from_bytes(data).unwrap().load_scene().unwrap();
    assert_eq!(scene.triangles.len(), 1);
}

#[test]
fn slicer_render_beats_marketing_cover() {
    let cover = [PNG_MAGIC, b"cover"].concat();
    let plate = [PNG_MAGIC, b"plate"].concat();
    let rels = rels(
        r#"<Relationship Target="/Auxiliaries/.thumbnails/thumbnail_3mf.png" Id="t" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/thumbnail"/>"#,
    );
    let with_plate = zip(&[
        ("_rels/.rels", rels.as_bytes()),
        ("Auxiliaries/.thumbnails/thumbnail_3mf.png", &cover),
        ("Metadata/plate_1.png", &plate),
    ]);
    assert_eq!(
        Package::from_bytes(with_plate)
            .unwrap()
            .embedded_thumbnail(),
        Some(plate)
    );

    // A cover photo alone is not used: rendering the model is more useful.
    let cover_only = zip(&[
        ("_rels/.rels", rels.as_bytes()),
        ("Auxiliaries/.thumbnails/thumbnail_3mf.png", &cover),
    ]);
    assert_eq!(
        Package::from_bytes(cover_only)
            .unwrap()
            .embedded_thumbnail(),
        None
    );
}

#[test]
fn thumbnail_from_relationship_and_garbage_is_ignored() {
    let rels = rels(
        r#"<Relationship Target="/Thumbnails/preview.png" Id="t" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/thumbnail"/>"#,
    );
    let png = [PNG_MAGIC, b"x"].concat();
    let data = zip(&[
        ("_rels/.rels", rels.as_bytes()),
        ("Metadata/thumbnail.png", b"not an image"),
        ("Thumbnails/preview.png", &png),
    ]);
    assert_eq!(
        Package::from_bytes(data).unwrap().embedded_thumbnail(),
        Some(png)
    );
}

#[test]
fn not_a_zip() {
    assert!(matches!(
        Package::from_bytes(b"solid cube".to_vec()),
        Err(Error::Zip(_))
    ));
}

/// Loads every `.3mf` under `$THREEMF_CORPUS` (e.g. a folder of downloads).
/// `THREEMF_CORPUS=~/models cargo test -p threemf --release -- --ignored corpus`
#[test]
#[ignore = "needs THREEMF_CORPUS pointing at real files"]
fn corpus() {
    let Ok(dir) = std::env::var("THREEMF_CORPUS") else {
        return;
    };
    let mut stack = vec![std::path::PathBuf::from(dir)];
    let (mut ok, mut failed) = (0, Vec::new());
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            stack.extend(
                std::fs::read_dir(&path)
                    .unwrap()
                    .flatten()
                    .map(|e| e.path()),
            );
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("3mf"))
        {
            match Package::open(&path).and_then(|mut p| p.load_scene()) {
                Ok(_) => ok += 1,
                Err(e) => failed.push(format!("{}: {e}", path.display())),
            }
        }
    }
    eprintln!("{ok} loaded");
    assert!(failed.is_empty(), "failed:\n{}", failed.join("\n"));
}

/// Bambu/Orca layout: colours come from slicer configs, not 3MF materials.
#[test]
fn bambu_filament_colours_paint_and_modifiers() {
    let rels = rels("");
    let root = r#"<model xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02"
      xmlns:p="http://schemas.microsoft.com/3dmanufacturing/production/2015/06">
     <resources>
      <object id="2"><components>
       <component p:path="/3D/Objects/object_1.model" objectid="1"/>
       <component p:path="/3D/Objects/object_1.model" objectid="3"/>
      </components></object>
     </resources>
     <build><item objectid="2"/></build></model>"#;
    let objects = r#"<model><resources>
      <object id="1"><mesh>
       <vertices><vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/><vertex x="0" y="1" z="0"/></vertices>
       <triangles><triangle v1="0" v2="1" v3="2"/><triangle v1="0" v2="2" v3="1" paint_color="8"/></triangles>
      </mesh></object>
      <object id="3"><mesh>
       <vertices><vertex x="0" y="0" z="9"/><vertex x="1" y="0" z="9"/><vertex x="0" y="1" z="9"/></vertices>
       <triangles><triangle v1="0" v2="1" v3="2"/></triangles>
      </mesh></object>
     </resources><build/></model>"#;
    let project = br##"{"filament_colour": ["#112233", "#AABBCC", "#FF0000"]}"##;
    let settings = r#"<config>
      <object id="2"><metadata key="extruder" value="3"/>
       <part id="1" subtype="normal_part"/>
       <part id="3" subtype="modifier_part"/>
      </object></config>"#;
    let data = zip(&[
        ("_rels/.rels", rels.as_bytes()),
        ("3D/3dmodel.model", root.as_bytes()),
        ("3D/Objects/object_1.model", objects.as_bytes()),
        ("Metadata/project_settings.config", project),
        ("Metadata/model_settings.config", settings.as_bytes()),
    ]);
    let scene = Package::from_bytes(data).unwrap().load_scene().unwrap();
    // Modifier (object 3) is hidden; object extruder 3 = red; painted triangle uses extruder 2.
    assert_eq!(scene.colors, [[255, 0, 0, 255], [0xAA, 0xBB, 0xCC, 255]]);
    assert!(
        scene.positions.iter().all(|p| p[2] < 1.0),
        "modifier geometry must not be drawn"
    );
}
