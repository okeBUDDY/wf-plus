//! The game's 2D transform (hl_3d.h): a 3x3 matrix applied to row vectors,
//! x' = x * m[0][0] + y * m[1][0] + m[2][0] and
//! y' = x * m[0][1] + y * m[1][1] + m[2][1]. The helpers keep the original operation order so results
//! match the original's float behaviour as closely as f32 allows.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub m: [[f32; 3]; 3],
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform {
    pub const IDENTITY: Transform = Transform { m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] };

    pub fn translation(x: f32, y: f32) -> Self {
        let mut t = Self::IDENTITY;
        t.translate(x, y);
        t
    }

    /// `ScaleTransform`.
    pub fn scale(&mut self, sx: f32, sy: f32) {
        self.m[0][0] *= sx;
        self.m[1][0] *= sx;
        self.m[2][0] *= sx;
        self.m[0][1] *= sy;
        self.m[1][1] *= sy;
        self.m[2][1] *= sy;
    }

    /// `TranslateTransform`.
    pub fn translate(&mut self, x: f32, y: f32) {
        self.m[2][0] += x;
        self.m[2][1] += y;
    }

    /// `MultiplyTransform(out, a, b)`: out = b x a in the original's naming
    /// (row-vector convention: apply `a` after `b`... see 0x4023d0).
    pub fn multiply(a: &Transform, b: &Transform) -> Transform {
        let t = |r: usize, c: usize, i: usize| b.m[r][i] * a.m[i][c];
        let s = |r: usize, c: usize, o: [usize; 3]| t(r, c, o[0]) + t(r, c, o[1]) + t(r, c, o[2]);
        // The compiled code adds each element's products in its own order,
        // which decides the last bit.
        Transform {
            m: [
                [s(0, 0, [1, 0, 2]), s(0, 1, [1, 2, 0]), s(0, 2, [1, 2, 0])],
                [s(1, 0, [2, 0, 1]), s(1, 1, [2, 1, 0]), s(1, 2, [2, 1, 0])],
                [s(2, 0, [1, 2, 0]), s(2, 1, [0, 2, 1]), s(2, 2, [0, 2, 1])],
            ],
        }
    }

    /// `RotateTransformZ`: rotates by `radians` (applied after the current
    /// transform's linear part, as the original multiplies Rotation x T).
    pub fn rotate_z(&mut self, radians: f32) {
        let mut r = Self::IDENTITY;
        r.m[0][1] = radians.sin();
        r.m[1][0] = -r.m[0][1];
        r.m[1][1] = radians.cos();
        r.m[0][0] = r.m[1][1];
        *self = Transform::multiply(&r, self);
    }

    /// `TransformPoint`.
    pub fn apply(&self, x: f32, y: f32) -> [f32; 2] {
        [
            self.m[0][0] * x + self.m[1][0] * y + self.m[2][0],
            self.m[0][1] * x + self.m[1][1] * y + self.m[2][1],
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A product as 1.08's code (0x4023d0) computes it, to the last bit.
    #[test]
    fn products_round_as_the_original() {
        let t = |m: [[u32; 3]; 3]| Transform { m: m.map(|r| r.map(f32::from_bits)) };
        let a = t([[0x3e892894, 0x3f76a4ab, 0], [0xbf76a4ab, 0x3e892894, 0], [0x42fd451b, 0x410b6552, 0x3f800000]]);
        let b = t([[0x3e740ce1, 0x3f789f86, 0], [0xbf789f86, 0x3e740ce1, 0], [0xc06e82fb, 0xbe80a5e0, 0x3f800000]]);
        let product = [[0xbf5f3104, 0x3efac574, 0], [0xbefac574, 0xbf5f3104, 0], [0x42fbc1e5, 0x40a1bd97, 0x3f800000]];
        assert_eq!(Transform::multiply(&a, &b).m.map(|r| r.map(f32::to_bits)), product);
    }
}
