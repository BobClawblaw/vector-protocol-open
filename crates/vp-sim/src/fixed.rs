//! 32.32 fixed-point number. Gameplay math stays integer so results are identical everywhere.

use core::ops::{Add, AddAssign, Mul, Neg, Sub, SubAssign};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Fixed(i64);

impl Fixed {
    pub const FRAC_BITS: u32 = 32;
    pub const ZERO: Fixed = Fixed(0);
    pub const ONE: Fixed = Fixed(1 << Self::FRAC_BITS);

    pub const fn from_int(v: i32) -> Self {
        Fixed((v as i64) << Self::FRAC_BITS)
    }

    pub const fn from_ratio(num: i32, den: i32) -> Self {
        Fixed(((num as i64) << Self::FRAC_BITS) / den as i64)
    }

    pub const fn raw(self) -> i64 {
        self.0
    }

    /// Integer part, rounded toward negative infinity.
    pub const fn floor(self) -> i64 {
        self.0 >> Self::FRAC_BITS
    }

    /// Asset data arrives as JSON floats; convert once at load, never at runtime.
    pub fn from_f64(v: f64) -> Fixed {
        Fixed((v * 4_294_967_296.0).round() as i64)
    }

    /// For rendering and debug output only.
    pub fn to_f64(self) -> f64 {
        self.0 as f64 / 4_294_967_296.0
    }

    pub const fn abs(self) -> Fixed {
        Fixed(if self.0 < 0 { -self.0 } else { self.0 })
    }

    pub const fn is_negative(self) -> bool {
        self.0 < 0
    }

    pub const fn min(self, o: Fixed) -> Fixed {
        Fixed(if self.0 < o.0 { self.0 } else { o.0 })
    }

    pub const fn max(self, o: Fixed) -> Fixed {
        Fixed(if self.0 > o.0 { self.0 } else { o.0 })
    }

    /// Fixed-point division, saturating at zero denominator.
    pub fn div(self, o: Fixed) -> Fixed {
        if o.0 == 0 {
            return Fixed::ZERO;
        }
        Fixed((((self.0 as i128) << Self::FRAC_BITS) / o.0 as i128) as i64)
    }

    pub const fn from_raw(raw: i64) -> Fixed {
        Fixed(raw)
    }

    /// Sine and cosine of an angle in radians, by range reduction to
    /// [-pi/4, pi/4] and Taylor series in fixed point: platform independent.
    pub fn sin_cos(self) -> (Fixed, Fixed) {
        // pi/2 in 32.32
        const HALF_PI: i64 = 6_746_518_852;
        let a = self.0 as i128;
        let q = (a + HALF_PI as i128 / 2).div_euclid(HALF_PI as i128);
        let r = Fixed((a - q * HALF_PI as i128) as i64);
        let r2 = r * r;
        // sin r = r(1 - r²/6(1 - r²/20(1 - r²/42(1 - r²/72))))
        let mut s = Fixed::ONE;
        for k in [72, 42, 20, 6] {
            s = Fixed::ONE - (r2 * s).div(Fixed::from_int(k));
        }
        let s = r * s;
        // cos r = 1 - r²/2(1 - r²/12(1 - r²/30(1 - r²/56)))
        let mut c = Fixed::ONE;
        for k in [56, 30, 12, 2] {
            c = Fixed::ONE - (r2 * c).div(Fixed::from_int(k));
        }
        match q.rem_euclid(4) {
            0 => (s, c),
            1 => (c, -s),
            2 => (-s, -c),
            _ => (-c, s),
        }
    }

    /// Integer square root via binary search (no floats, platform independent).
    pub fn sqrt(self) -> Fixed {
        if self.0 <= 0 {
            return Fixed::ZERO;
        }
        let v = (self.0 as u128) << Self::FRAC_BITS;
        let mut lo: u128 = 0;
        let mut hi: u128 = 1u128 << 48;
        while lo < hi {
            let mid = (lo + hi + 1) / 2;
            if mid * mid <= v {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        Fixed(lo as i64)
    }
}

impl Add for Fixed {
    type Output = Fixed;
    fn add(self, o: Fixed) -> Fixed {
        Fixed(self.0 + o.0)
    }
}

impl AddAssign for Fixed {
    fn add_assign(&mut self, o: Fixed) {
        self.0 += o.0;
    }
}

impl Sub for Fixed {
    type Output = Fixed;
    fn sub(self, o: Fixed) -> Fixed {
        Fixed(self.0 - o.0)
    }
}

impl SubAssign for Fixed {
    fn sub_assign(&mut self, o: Fixed) {
        self.0 -= o.0;
    }
}

/// Products round toward zero (as division does), so `(-a) * b == -(a * b)`
/// exactly: a world and its point reflection stay exact mirror images.
impl Mul for Fixed {
    type Output = Fixed;
    fn mul(self, o: Fixed) -> Fixed {
        Fixed(((self.0 as i128 * o.0 as i128) / (1i128 << Self::FRAC_BITS)) as i64)
    }
}

impl Neg for Fixed {
    type Output = Fixed;
    fn neg(self) -> Fixed {
        Fixed(-self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arithmetic() {
        let half = Fixed::from_ratio(1, 2);
        assert_eq!(half + half, Fixed::ONE);
        assert_eq!(
            (Fixed::from_int(3) * half).raw(),
            Fixed::from_ratio(3, 2).raw()
        );
        assert_eq!(Fixed::from_int(-3).floor(), -3);
        let (a, b) = (Fixed::from_ratio(-7, 3), Fixed::from_ratio(5, 11));
        assert_eq!(a * b, -(-a * b));
        assert_eq!(a.div(b), -(-a).div(b));
    }

    #[test]
    fn sin_cos() {
        for deg in (-720..=720).step_by(7) {
            let rad = deg as f64 * std::f64::consts::PI / 180.0;
            let (s, c) = Fixed::from_f64(rad).sin_cos();
            assert!((s.to_f64() - rad.sin()).abs() < 1e-6, "sin {deg}");
            assert!((c.to_f64() - rad.cos()).abs() < 1e-6, "cos {deg}");
        }
    }
}
