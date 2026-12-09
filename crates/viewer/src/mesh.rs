//! CPU-side preparation of GPU vertex data (runs on a worker thread).

use std::path::Path;

use bytemuck::{Pod, Zeroable};
use glam::Vec3;

/// Interleaved vertex: flat face normal and sRGB colour per triangle corner.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub color: [u8; 4],
}

#[derive(Debug)]
pub struct MeshData {
    pub vertices: Vec<Vertex>,
    pub min: Vec3,
    pub max: Vec3,
    pub triangles: usize,
}

/// Loads a 3MF file and expands it to flat-shaded triangles.
pub fn load(path: &Path) -> Result<MeshData, threemf::Error> {
    let scene = threemf::Package::open(path)?.load_scene()?;
    let (min, max) = scene.bounds().ok_or(threemf::Error::NoGeometry)?;
    Ok(from_scene(&scene, Vec3::from(min), Vec3::from(max)))
}

fn from_scene(scene: &threemf::Scene, min: Vec3, max: Vec3) -> MeshData {
    let mut vertices = Vec::with_capacity(scene.triangles.len() * 3);
    for (tri, &color) in scene.triangles.iter().zip(&scene.colors) {
        let p = tri.map(|i| Vec3::from(scene.positions[i as usize]));
        let n = (p[1] - p[0]).cross(p[2] - p[0]);
        if n.length_squared() <= f32::MIN_POSITIVE {
            continue;
        }
        let normal = n.normalize().to_array();
        vertices.extend(p.map(|p| Vertex {
            position: p.to_array(),
            normal,
            color,
        }));
    }
    MeshData {
        triangles: vertices.len() / 3,
        vertices,
        min,
        max,
    }
}

/// `1234567` -> `1 234 567` (thin spaces, locale-neutral).
pub fn group_thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 * 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('\u{2009}');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thousands() {
        assert_eq!(group_thousands(0), "0");
        assert_eq!(group_thousands(999), "999");
        assert_eq!(group_thousands(1000), "1\u{2009}000");
        assert_eq!(group_thousands(1_221_274), "1\u{2009}221\u{2009}274");
    }

    #[test]
    fn expands_triangles_and_drops_degenerate_ones() {
        let scene = threemf::Scene {
            positions: vec![
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [2.0, 0.0, 0.0],
            ],
            triangles: vec![[0, 1, 2], [0, 1, 3]],
            colors: vec![[1, 2, 3, 255], [4, 5, 6, 255]],
        };
        let mesh = from_scene(&scene, Vec3::ZERO, Vec3::ONE);
        assert_eq!(mesh.triangles, 1);
        assert_eq!(mesh.vertices.len(), 3);
        assert_eq!(mesh.vertices[0].normal, [0.0, 0.0, 1.0]);
        assert_eq!(mesh.vertices[2].color, [1, 2, 3, 255]);
        assert_eq!(size_of::<Vertex>(), 28);
    }
}
