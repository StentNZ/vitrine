/// Affine transform as stored by 3MF: a 4x3 matrix used with row vectors,
/// `p' = [x y z 1] * M`, serialised as `m00 m01 m02 m10 m11 m12 m20 m21 m22 m30 m31 m32`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform(pub [f32; 12]);

impl Transform {
    pub const IDENTITY: Self = Self([
        1.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, //
        0.0, 0.0, 1.0, //
        0.0, 0.0, 0.0,
    ]);

    /// Parses the 12-number `transform` attribute. Returns `None` on malformed input.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        let mut m = [0.0f32; 12];
        let mut it = s.split_ascii_whitespace();
        for slot in &mut m {
            *slot = it.next()?.parse().ok().filter(|v: &f32| v.is_finite())?;
        }
        it.next().is_none().then_some(Self(m))
    }

    #[must_use]
    pub fn uniform_scale(s: f32) -> Self {
        let mut t = Self::IDENTITY;
        t.0[0] = s;
        t.0[4] = s;
        t.0[8] = s;
        t
    }

    #[inline]
    #[must_use]
    pub fn apply(&self, [x, y, z]: [f32; 3]) -> [f32; 3] {
        let m = &self.0;
        [
            x * m[0] + y * m[3] + z * m[6] + m[9],
            x * m[1] + y * m[4] + z * m[7] + m[10],
            x * m[2] + y * m[5] + z * m[8] + m[11],
        ]
    }

    /// Returns the transform that applies `self` first and then `outer`.
    #[must_use]
    pub fn then(&self, outer: &Self) -> Self {
        let a = &self.0;
        let b = &outer.0;
        let mut r = [0.0f32; 12];
        for row in 0..3 {
            for col in 0..3 {
                r[row * 3 + col] = (0..3).map(|k| a[row * 3 + k] * b[k * 3 + col]).sum();
            }
        }
        // Translation row: t_a * B_linear + t_b
        for col in 0..3 {
            r[9 + col] = (0..3).map(|k| a[9 + k] * b[k * 3 + col]).sum::<f32>() + b[9 + col];
        }
        Self(r)
    }
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_rejects_wrong_arity_and_nan() {
        assert!(Transform::parse("1 0 0 0 1 0 0 0 1 0 0").is_none());
        assert!(Transform::parse("1 0 0 0 1 0 0 0 1 0 0 0 0").is_none());
        assert!(Transform::parse("NaN 0 0 0 1 0 0 0 1 0 0 0").is_none());
        assert_eq!(
            Transform::parse(" 1 0 0  0 1 0 0 0 1 0 0 0 "),
            Some(Transform::IDENTITY)
        );
    }

    #[test]
    fn composition_order_matches_3mf_semantics() {
        let scale = Transform::uniform_scale(2.0);
        let shift = Transform::parse("1 0 0 0 1 0 0 0 1 10 0 0").unwrap();
        // Scale first, then shift.
        assert_eq!(scale.then(&shift).apply([1.0, 1.0, 1.0]), [12.0, 2.0, 2.0]);
        // Shift first, then scale.
        assert_eq!(shift.then(&scale).apply([1.0, 1.0, 1.0]), [22.0, 2.0, 2.0]);
    }
}
