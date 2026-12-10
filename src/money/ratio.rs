//! Exact fractions, for amounts between two operations and for rates.

use laravel::numeric::Decimal;
use num_bigint::BigInt;
use num_integer::Integer;
use num_traits::{One, Signed, Zero};

use super::Rounding;

/// `num / den`, reduced, with `den > 0`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Ratio {
    num: BigInt,
    den: BigInt,
}

/// The longest number text accepted, so a request can't make the parser do unbounded work.
const MAX_DIGITS: usize = 100;

impl Ratio {
    pub(crate) fn new(num: impl Into<BigInt>, den: impl Into<BigInt>) -> Option<Self> {
        let (num, den) = (num.into(), den.into());
        if den.is_zero() {
            return None;
        }
        let divisor = num.gcd(&den);
        let sign = if den.is_negative() { -1 } else { 1 };
        Some(Self {
            num: &num / &divisor * sign,
            den: &den / &divisor * sign,
        })
    }

    /// A `Decimal`'s exact value; it displays every digit it has, without an exponent.
    pub(crate) fn decimal(decimal: &Decimal) -> Option<Self> {
        Self::parse(&decimal.to_string())
    }

    pub(crate) fn int(value: impl Into<BigInt>) -> Self {
        Self {
            num: value.into(),
            den: BigInt::one(),
        }
    }

    /// Plain decimal text: an optional sign, digits, and an optional point with more digits.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let unsigned = text.strip_prefix(['-', '+']).unwrap_or(text);
        let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
        let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
        if (whole.is_empty() && fraction.is_empty())
            || !digits(whole)
            || !digits(fraction)
            || whole.len() + fraction.len() > MAX_DIGITS
        {
            return None;
        }
        let num: BigInt = format!("{whole}{fraction}").parse().unwrap_or_default();
        let num = if text.starts_with('-') { -num } else { num };
        Self::new(num, BigInt::from(10).pow(fraction.len() as u32))
    }

    pub(crate) fn is_zero(&self) -> bool {
        self.num.is_zero()
    }

    pub(crate) fn is_negative(&self) -> bool {
        self.num.is_negative()
    }

    pub(crate) fn add(&self, other: &Self) -> Self {
        Self::new(
            &self.num * &other.den + &other.num * &self.den,
            &self.den * &other.den,
        )
        .expect("denominators are never zero")
    }

    pub(crate) fn sub(&self, other: &Self) -> Self {
        self.add(&Self {
            num: -&other.num,
            den: other.den.clone(),
        })
    }

    pub(crate) fn mul(&self, other: &Self) -> Self {
        Self::new(&self.num * &other.num, &self.den * &other.den)
            .expect("denominators are never zero")
    }

    pub(crate) fn div(&self, other: &Self) -> Option<Self> {
        Self::new(&self.num * &other.den, &self.den * &other.num)
    }

    /// The fraction times `10^exponent`.
    pub(crate) fn scale(&self, exponent: i32) -> Self {
        let power = BigInt::from(10).pow(exponent.unsigned_abs());
        if exponent >= 0 {
            self.mul(&Self::int(power))
        } else {
            self.div(&Self::int(power))
                .expect("powers of ten aren't zero")
        }
    }

    /// The whole number `rounding` gives, or `None` when `Rounding::Unnecessary` meets a fraction.
    pub(crate) fn round(&self, rounding: Rounding) -> Option<BigInt> {
        let floor = self.num.div_floor(&self.den);
        let rest = &self.num - &floor * &self.den;
        if rest.is_zero() {
            return Some(floor);
        }
        let ceiling = &floor + 1;
        let positive = self.num.is_positive();
        let twice = &rest * 2;
        let up = match rounding {
            Rounding::Unnecessary => return None,
            Rounding::Up => positive,
            Rounding::Down => !positive,
            Rounding::Ceiling => true,
            Rounding::Floor => false,
            _ if twice != self.den => twice > self.den,
            Rounding::HalfUp => positive,
            Rounding::HalfDown => !positive,
            Rounding::HalfCeiling => true,
            Rounding::HalfFloor => false,
            Rounding::HalfEven => floor.is_odd(),
        };
        Some(if up { ceiling } else { floor })
    }

    /// The fraction rounded half-even to `digits` significant digits.
    pub(crate) fn significant(&self, digits: i32) -> Self {
        if self.is_zero() {
            return self.clone();
        }
        // The power of ten at or below |x|: 10^magnitude <= |x| < 10^(magnitude + 1).
        let absolute = Self {
            num: self.num.abs(),
            den: self.den.clone(),
        };
        let mut magnitude =
            absolute.num.to_string().len() as i32 - absolute.den.to_string().len() as i32;
        while absolute.scale(-magnitude).num < absolute.scale(-magnitude).den {
            magnitude -= 1;
        }
        while absolute.scale(-magnitude - 1).num >= absolute.scale(-magnitude - 1).den {
            magnitude += 1;
        }
        let shift = digits - 1 - magnitude;
        let rounded = self
            .scale(shift)
            .round(Rounding::HalfEven)
            .expect("half-even always rounds");
        Self::int(rounded).scale(-shift)
    }

    /// Plain decimal text with exactly `places` decimals, rounded half-even.
    pub(crate) fn to_decimal_string(&self, places: u32) -> String {
        let scaled = self
            .scale(places as i32)
            .round(Rounding::HalfEven)
            .expect("half-even always rounds");
        decimal_string(&scaled, places)
    }

    /// Plain decimal text, exact, when the denominator is a power of ten (or divides one).
    pub(crate) fn to_exact_string(&self) -> Option<String> {
        (0..=60).find_map(|places| {
            let scaled = self.scale(places);
            scaled
                .den
                .is_one()
                .then(|| decimal_string(&scaled.num, places as u32))
        })
    }
}

/// `minor / 10^places` as plain decimal text, such as `-0.05`.
pub(crate) fn decimal_string(minor: &BigInt, places: u32) -> String {
    let digits = minor.abs().to_string();
    let sign = if minor.is_negative() { "-" } else { "" };
    if places == 0 {
        return format!("{sign}{digits}");
    }
    let places = places as usize;
    let digits = format!("{digits:0>width$}", width = places + 1);
    let (whole, fraction) = digits.split_at(digits.len() - places);
    format!("{sign}{whole}.{fraction}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ratio(text: &str) -> Ratio {
        Ratio::parse(text).unwrap()
    }

    #[test]
    fn parses_plain_decimals_only() {
        assert_eq!(ratio("-1.50"), Ratio::new(-3, 2).unwrap());
        assert_eq!(ratio("+.5"), Ratio::new(1, 2).unwrap());
        assert_eq!(ratio("5."), Ratio::int(5));
        for bad in ["", ".", "1,5", "1e3", "1.2.3", "--1", " 1 2", "0x10", "١"] {
            assert_eq!(Ratio::parse(bad), None, "{bad:?}");
        }
        assert_eq!(Ratio::parse(&"9".repeat(101)), None);
    }

    #[test]
    fn every_mode_rounds_as_its_table_says() {
        let rows: [(Rounding, [i64; 6]); 9] = [
            (Rounding::Up, [3, 2, -2, -3, 2, -2]),
            (Rounding::Down, [2, 1, -1, -2, 1, -1]),
            (Rounding::Ceiling, [3, 2, -1, -2, 2, -1]),
            (Rounding::Floor, [2, 1, -2, -3, 1, -2]),
            (Rounding::HalfUp, [3, 2, -2, -3, 1, -1]),
            (Rounding::HalfDown, [2, 1, -1, -2, 1, -1]),
            (Rounding::HalfCeiling, [3, 2, -1, -2, 1, -1]),
            (Rounding::HalfFloor, [2, 1, -2, -3, 1, -1]),
            (Rounding::HalfEven, [2, 2, -2, -2, 1, -1]),
        ];
        let inputs = ["2.5", "1.5", "-1.5", "-2.5", "1.2", "-1.2"];
        for (mode, expected) in rows {
            for (input, want) in inputs.iter().zip(expected) {
                assert_eq!(
                    ratio(input).round(mode),
                    Some(BigInt::from(want)),
                    "{mode:?} {input}"
                );
            }
        }
        assert_eq!(ratio("1.2").round(Rounding::Unnecessary), None);
        assert_eq!(
            ratio("-7").round(Rounding::Unnecessary),
            Some(BigInt::from(-7))
        );
    }

    #[test]
    fn halves_are_exact_ties_and_near_ties_are_not() {
        // 0.5000...01 is past the tie, 0.4999...9 short of it, at any length.
        assert_eq!(
            ratio("0.50000000000000000001").round(Rounding::HalfDown),
            Some(1.into())
        );
        assert_eq!(
            ratio("0.49999999999999999999").round(Rounding::HalfUp),
            Some(0.into())
        );
        // A third times three is exactly one, so nothing is left to round.
        let third = Ratio::int(1).div(&Ratio::int(3)).unwrap();
        assert_eq!(
            third.mul(&Ratio::int(3)).round(Rounding::Unnecessary),
            Some(1.into())
        );
    }

    #[test]
    fn significant_digits_and_text() {
        let third = Ratio::new(1, 3).unwrap();
        assert_eq!(third.significant(4).to_exact_string().unwrap(), "0.3333");
        assert_eq!(
            ratio("123456.789")
                .significant(4)
                .to_exact_string()
                .unwrap(),
            "123500"
        );
        assert_eq!(
            ratio("0.000123456")
                .significant(2)
                .to_exact_string()
                .unwrap(),
            "0.00012"
        );
        assert_eq!(ratio("-0.05").to_exact_string().unwrap(), "-0.05");
        assert_eq!(ratio("2").to_decimal_string(2), "2.00");
        assert_eq!(Ratio::new(2, 3).unwrap().to_decimal_string(3), "0.667");
        assert_eq!(third.to_exact_string(), None);
    }
}
