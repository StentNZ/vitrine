//! Software renderer for thumbnails.
//!
//! Draws a [`Scene`] with an orthographic camera from the front-right-top (the
//! usual slicer view), flat shading and a z-buffer, supersampled 2x for
//! anti-aliasing. No GPU or display server is needed, which matters because
//! thumbnailers run sandboxed and headless.

#![forbid(unsafe_code)]

use glam::{Vec2, Vec3};
use threemf::Scene;

/// Straight-alpha RGBA8 image, rows top to bottom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Supersampling factor per axis.
const SSAA: u32 = 2;
/// Empty border around the model as a fraction of the image size.
const MARGIN: f32 = 0.06;
const AMBIENT: f32 = 0.38;
const DIFFUSE: f32 = 0.62;

/// Camera direction (from target towards eye) in 3MF world space, Z up, -Y front.
fn eye_direction() -> Vec3 {
    let (az, el) = (35f32.to_radians(), 28f32.to_radians());
    Vec3::new(az.sin() * el.cos(), -az.cos() * el.cos(), el.sin())
}

struct Camera {
    right: Vec3,
    up: Vec3,
    /// Points away from the eye; larger depth is farther.
    forward: Vec3,
    light: Vec3,
}

impl Camera {
    fn new() -> Self {
        let forward = -eye_direction();
        let right = forward.cross(Vec3::Z).normalize();
        let up = right.cross(forward);
        // Key light from the upper left, slightly in front of the model.
        let light = (-0.45 * right + 0.65 * up - 0.6 * forward).normalize();
        Self {
            right,
            up,
            forward,
            light,
        }
    }

    fn project(&self, p: Vec3) -> Vec3 {
        Vec3::new(p.dot(self.right), p.dot(self.up), p.dot(self.forward))
    }
}

/// Renders `scene` into a `size` x `size` image with a transparent background.
///
/// An empty scene yields a fully transparent image.
#[must_use]
pub fn render(scene: &Scene, size: u32) -> RgbaImage {
    let size = size.max(1);
    let s = size * SSAA;
    let cam = Camera::new();

    let projected: Vec<Vec3> = scene
        .positions
        .iter()
        .map(|&p| cam.project(Vec3::from_array(p)))
        .collect();

    let mut target = Target::new(s);
    if let Some((min, max)) = extents_2d(&projected) {
        let extent = (max - min).max(Vec2::splat(f32::EPSILON));
        let usable = s as f32 * (1.0 - 2.0 * MARGIN);
        let scale = usable / extent.x.max(extent.y);
        let center = (min + max) * 0.5;
        let half = s as f32 * 0.5;
        let to_screen = |p: Vec3| {
            Vec3::new(
                half + (p.x - center.x) * scale,
                half - (p.y - center.y) * scale,
                p.z,
            )
        };

        for (tri, color) in scene.triangles.iter().zip(&scene.colors) {
            let [a, b, c] = tri
                .map(|i| scene.positions[i as usize])
                .map(Vec3::from_array);
            let normal = (b - a).cross(c - a);
            if normal.length_squared() <= f32::MIN_POSITIVE {
                continue; // degenerate
            }
            let mut n = normal.normalize();
            if n.dot(cam.forward) > 0.0 {
                n = -n; // two-sided lighting: meshes are not always closed/oriented
            }
            let shade = AMBIENT + DIFFUSE * n.dot(cam.light).max(0.0);
            let rgb = [0, 1, 2].map(|i| (f32::from(color[i]) * shade).min(255.0) as u8);
            let pts = tri.map(|i| to_screen(projected[i as usize]));
            target.fill_triangle(pts, [rgb[0], rgb[1], rgb[2], 255]);
        }
    }
    target.downsample(SSAA)
}

fn extents_2d(points: &[Vec3]) -> Option<(Vec2, Vec2)> {
    let first = points.first()?.truncate();
    Some(points.iter().fold((first, first), |(lo, hi), p| {
        (lo.min(p.truncate()), hi.max(p.truncate()))
    }))
}

struct Target {
    size: u32,
    color: Vec<[u8; 4]>,
    depth: Vec<f32>,
}

impl Target {
    fn new(size: u32) -> Self {
        let n = (size * size) as usize;
        Self {
            size,
            color: vec![[0; 4]; n],
            depth: vec![f32::INFINITY; n],
        }
    }

    /// Rasterizes one triangle with pixel-center sampling and a depth test.
    fn fill_triangle(&mut self, [a, b, c]: [Vec3; 3], rgba: [u8; 4]) {
        let area = edge(a, b, c);
        if area.abs() <= f32::EPSILON {
            return;
        }
        let max = (self.size - 1) as f32;
        let x0 = a.x.min(b.x).min(c.x).floor().clamp(0.0, max) as u32;
        let x1 = a.x.max(b.x).max(c.x).ceil().clamp(0.0, max) as u32;
        let y0 = a.y.min(b.y).min(c.y).floor().clamp(0.0, max) as u32;
        let y1 = a.y.max(b.y).max(c.y).ceil().clamp(0.0, max) as u32;
        let inv_area = 1.0 / area;

        for y in y0..=y1 {
            let row = (y * self.size) as usize;
            for x in x0..=x1 {
                let p = Vec3::new(x as f32 + 0.5, y as f32 + 0.5, 0.0);
                // Normalised barycentrics; same sign as `area` means inside.
                let w0 = edge(b, c, p) * inv_area;
                let w1 = edge(c, a, p) * inv_area;
                let w2 = edge(a, b, p) * inv_area;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let z = w0 * a.z + w1 * b.z + w2 * c.z;
                let i = row + x as usize;
                if z < self.depth[i] {
                    self.depth[i] = z;
                    self.color[i] = rgba;
                }
            }
        }
    }

    /// Box-filters `factor` x `factor` blocks into one pixel, using
    /// alpha-weighted colour so edges blend into transparency correctly.
    fn downsample(&self, factor: u32) -> RgbaImage {
        let out = self.size / factor;
        let mut pixels = Vec::with_capacity((out * out * 4) as usize);
        for oy in 0..out {
            for ox in 0..out {
                let mut acc = [0u32; 4];
                for sy in 0..factor {
                    for sx in 0..factor {
                        let i = ((oy * factor + sy) * self.size + ox * factor + sx) as usize;
                        let [r, g, b, a] = self.color[i].map(u32::from);
                        acc[0] += r * a;
                        acc[1] += g * a;
                        acc[2] += b * a;
                        acc[3] += a;
                    }
                }
                let alpha = acc[3];
                let avg = |c: u32| c.checked_div(alpha).unwrap_or(0) as u8;
                pixels.extend_from_slice(&[
                    avg(acc[0]),
                    avg(acc[1]),
                    avg(acc[2]),
                    (alpha / (factor * factor)) as u8,
                ]);
            }
        }
        RgbaImage {
            width: out,
            height: out,
            pixels,
        }
    }
}

#[inline]
fn edge(a: Vec3, b: Vec3, p: Vec3) -> f32 {
    (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Axis-aligned cube from (0,0,0) to (1,1,1), outward winding.
    fn cube(color: [u8; 4]) -> Scene {
        let positions = (0..8)
            .map(|i| [(i & 1) as f32, ((i >> 1) & 1) as f32, ((i >> 2) & 1) as f32])
            .collect();
        let quads = [
            [0, 2, 3, 1], // bottom
            [4, 5, 7, 6], // top
            [0, 1, 5, 4], // front
            [2, 6, 7, 3], // back
            [0, 4, 6, 2], // left
            [1, 3, 7, 5], // right
        ];
        let triangles: Vec<[u32; 3]> = quads
            .iter()
            .flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]])
            .collect();
        let colors = vec![color; triangles.len()];
        Scene {
            positions,
            triangles,
            colors,
        }
    }

    fn pixel(img: &RgbaImage, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * img.width + x) * 4) as usize;
        img.pixels[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn empty_scene_is_transparent() {
        let img = render(&Scene::default(), 16);
        assert_eq!((img.width, img.height), (16, 16));
        assert!(img.pixels.iter().all(|&b| b == 0));
    }

    #[test]
    fn cube_fills_center_and_leaves_corners_transparent() {
        let img = render(&cube([200, 50, 50, 255]), 64);
        assert_eq!(img.pixels.len(), 64 * 64 * 4);

        let center = pixel(&img, 32, 32);
        assert_eq!(center[3], 255);
        assert!(
            center[0] > center[1],
            "model colour should dominate: {center:?}"
        );
        assert_eq!(pixel(&img, 0, 0)[3], 0);
        assert_eq!(pixel(&img, 63, 63)[3], 0);
    }

    #[test]
    fn visible_faces_are_shaded_differently() {
        let img = render(&cube([255, 255, 255, 255]), 128);
        let mut shades: Vec<u8> = img
            .pixels
            .chunks(4)
            .filter(|p| p[3] == 255)
            .map(|p| p[0])
            .collect();
        shades.sort_unstable();
        shades.dedup();
        assert!(
            shades.len() >= 3,
            "top/front/side should differ: {shades:?}"
        );
    }

    #[test]
    fn rendering_is_deterministic() {
        let scene = cube([10, 200, 10, 255]);
        assert_eq!(render(&scene, 48), render(&scene, 48));
    }
}
