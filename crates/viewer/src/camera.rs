//! Orbit camera around the model, Z up (3MF convention).

use glam::{Mat4, Vec3};

const FOV_Y: f32 = 30.0 * std::f32::consts::PI / 180.0;
/// Same default view as the thumbnails: front-right, from above.
const DEFAULT_YAW: f32 = 35.0 * std::f32::consts::PI / 180.0;
const DEFAULT_PITCH: f32 = 28.0 * std::f32::consts::PI / 180.0;
const MAX_PITCH: f32 = 89.0 * std::f32::consts::PI / 180.0;
const ROTATE_SPEED: f32 = 0.008; // radians per pixel

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    target: Vec3,
    radius: f32,
    distance: f32,
    yaw: f32,
    pitch: f32,
}

impl Camera {
    /// Frames the axis-aligned box `min..max`.
    pub fn framing(min: Vec3, max: Vec3) -> Self {
        let radius = ((max - min).length() * 0.5).max(1e-3);
        Self {
            target: (min + max) * 0.5,
            radius,
            distance: Self::fit_distance(radius),
            yaw: DEFAULT_YAW,
            pitch: DEFAULT_PITCH,
        }
    }

    fn fit_distance(radius: f32) -> f32 {
        radius / (FOV_Y * 0.5).sin() * 1.08
    }

    /// Direction from the target towards the eye.
    fn eye_dir(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        Vec3::new(sy * cp, -cy * cp, sp)
    }

    pub fn eye(&self) -> Vec3 {
        self.target + self.eye_dir() * self.distance
    }

    pub fn view(&self) -> Mat4 {
        glam::camera::rh::view::look_at_mat4(self.eye(), self.target, Vec3::Z)
    }

    pub fn projection(&self, aspect: f32) -> Mat4 {
        let near = (self.distance - self.radius * 2.0).max(self.distance * 0.01);
        let far = self.distance + self.radius * 2.0;
        glam::camera::rh::proj::opengl::perspective(FOV_Y, aspect.max(1e-3), near, far)
    }

    /// Rotates by a pointer movement in pixels.
    pub fn rotate(&mut self, dx: f32, dy: f32) {
        self.yaw -= dx * ROTATE_SPEED;
        self.pitch = (self.pitch + dy * ROTATE_SPEED).clamp(-MAX_PITCH, MAX_PITCH);
    }

    /// Moves the target so the model follows the pointer; `viewport_height` in pixels.
    pub fn pan(&mut self, dx: f32, dy: f32, viewport_height: f32) {
        let world_per_px = 2.0 * self.distance * (FOV_Y * 0.5).tan() / viewport_height.max(1.0);
        let forward = -self.eye_dir();
        let right = forward.cross(Vec3::Z).normalize_or(Vec3::X);
        let up = right.cross(forward);
        self.target += (-dx * right + dy * up) * world_per_px;
    }

    /// Multiplies the distance; `factor < 1` zooms in.
    pub fn zoom(&mut self, factor: f32) {
        let fit = Self::fit_distance(self.radius);
        self.distance = (self.distance * factor).clamp(fit * 0.02, fit * 20.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube() -> Camera {
        Camera::framing(Vec3::ZERO, Vec3::splat(10.0))
    }

    #[test]
    fn framing_looks_at_center_from_front_right_top() {
        let cam = cube();
        let eye = cam.eye();
        assert!(eye.x > 5.0 && eye.y < 5.0 && eye.z > 5.0, "{eye}");
        let center = cam.view().transform_point3(Vec3::splat(5.0));
        assert!(center.x.abs() < 1e-3 && center.y.abs() < 1e-3 && center.z < 0.0);
    }

    #[test]
    fn whole_model_is_inside_the_frustum() {
        let cam = cube();
        let m = cam.projection(1.0) * cam.view();
        for i in 0..8 {
            let corner = Vec3::new(
                f32::from(u8::from(i & 1 != 0)) * 10.0,
                f32::from(u8::from(i & 2 != 0)) * 10.0,
                f32::from(u8::from(i & 4 != 0)) * 10.0,
            );
            let ndc = m.project_point3(corner);
            assert!(ndc.abs().max_element() <= 1.0, "corner {corner} -> {ndc}");
        }
    }

    #[test]
    fn pitch_is_clamped_and_zoom_bounded() {
        let mut cam = cube();
        cam.rotate(0.0, 1e6);
        assert!(cam.pitch <= MAX_PITCH);
        for _ in 0..1000 {
            cam.zoom(0.5);
        }
        assert!(cam.distance > 0.0);
        assert!(cam.view().is_finite());
    }

    #[test]
    fn pan_moves_target_sideways() {
        let mut cam = cube();
        let before = cam.target;
        cam.pan(100.0, 0.0, 500.0);
        assert!((cam.target - before).length() > 0.0);
        assert!(
            (cam.target.z - before.z).abs() < 1e-4,
            "horizontal drag stays horizontal"
        );
    }
}
