//! Fixed-point 3-vectors: positions on the planet's surface and directions
//! along it. Every operation is odd under negation, so the point reflection
//! that maps one seat onto the other is exact.

use crate::fixed::Fixed;
use core::ops::{Add, AddAssign, Mul, Neg, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct V3 {
    pub x: Fixed,
    pub y: Fixed,
    pub z: Fixed,
}

impl V3 {
    pub const ZERO: V3 = V3::new(Fixed::ZERO, Fixed::ZERO, Fixed::ZERO);

    pub const fn new(x: Fixed, y: Fixed, z: Fixed) -> V3 {
        V3 { x, y, z }
    }

    pub fn ints(x: i32, y: i32, z: i32) -> V3 {
        V3::new(Fixed::from_int(x), Fixed::from_int(y), Fixed::from_int(z))
    }

    pub fn dot(self, o: V3) -> Fixed {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    pub fn cross(self, o: V3) -> V3 {
        V3::new(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }

    pub fn len2(self) -> Fixed {
        self.dot(self)
    }

    pub fn len(self) -> Fixed {
        self.len2().sqrt()
    }

    /// Squared straight-line (chord) distance.
    pub fn dist2(self, o: V3) -> Fixed {
        (self - o).len2()
    }

    /// This vector scaled to length `l`; zero stays zero.
    pub fn with_len(self, l: Fixed) -> V3 {
        let n = self.len();
        if n <= Fixed::ZERO {
            return V3::ZERO;
        }
        V3::new(self.x * l.div(n), self.y * l.div(n), self.z * l.div(n))
    }

    pub fn scale(self, k: Fixed) -> V3 {
        V3::new(self.x * k, self.y * k, self.z * k)
    }

    pub fn to_f64(self) -> [f64; 3] {
        [self.x.to_f64(), self.y.to_f64(), self.z.to_f64()]
    }
}

impl Add for V3 {
    type Output = V3;
    fn add(self, o: V3) -> V3 {
        V3::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}

impl AddAssign for V3 {
    fn add_assign(&mut self, o: V3) {
        *self = *self + o;
    }
}

impl Sub for V3 {
    type Output = V3;
    fn sub(self, o: V3) -> V3 {
        V3::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}

impl Neg for V3 {
    type Output = V3;
    fn neg(self) -> V3 {
        V3::new(-self.x, -self.y, -self.z)
    }
}

impl Mul<Fixed> for V3 {
    type Output = V3;
    fn mul(self, k: Fixed) -> V3 {
        self.scale(k)
    }
}
