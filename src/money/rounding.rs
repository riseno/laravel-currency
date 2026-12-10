use serde::{Deserialize, Serialize};

/// How to round a result that falls between two amounts: the ten modes of brick/money.
///
/// Nothing rounds on its own; every operation that can round takes one. `HalfUp` is what people
/// expect on a price; `HalfEven` (banker's rounding) keeps totals from drifting upward.
///
/// | Mode | 2.5 | 1.5 | -1.5 | -2.5 | 1.2 | -1.2 |
/// | --- | --- | --- | --- | --- | --- | --- |
/// | `Up` (away from zero) | 3 | 2 | -2 | -3 | 2 | -2 |
/// | `Down` (toward zero) | 2 | 1 | -1 | -2 | 1 | -1 |
/// | `Ceiling` (toward +∞) | 3 | 2 | -1 | -2 | 2 | -1 |
/// | `Floor` (toward -∞) | 2 | 1 | -2 | -3 | 1 | -2 |
/// | `HalfUp` | 3 | 2 | -2 | -3 | 1 | -1 |
/// | `HalfDown` | 2 | 1 | -1 | -2 | 1 | -1 |
/// | `HalfCeiling` | 3 | 2 | -1 | -2 | 1 | -1 |
/// | `HalfFloor` | 2 | 1 | -2 | -3 | 1 | -1 |
/// | `HalfEven` | 2 | 2 | -2 | -2 | 1 | -1 |
/// | `Unnecessary` | error | error | error | error | error | error |
///
/// ```
/// use laravel_currency::{Money, Rounding};
///
/// let price = Money::of("10.00", "USD")?;
///
/// assert_eq!(price.divide(3, Rounding::Up)?.to_string(), "3.34 USD");
/// assert_eq!(price.divide(3, Rounding::HalfUp)?.to_string(), "3.33 USD");
/// assert!(price.divide(3, Rounding::Unnecessary).is_err());
/// # Ok::<_, laravel_currency::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rounding {
    /// Away from zero.
    Up,
    /// Toward zero, which truncates.
    Down,
    /// Toward positive infinity.
    Ceiling,
    /// Toward negative infinity.
    Floor,
    /// To the nearest, and a tie away from zero.
    HalfUp,
    /// To the nearest, and a tie toward zero.
    HalfDown,
    /// To the nearest, and a tie toward positive infinity.
    HalfCeiling,
    /// To the nearest, and a tie toward negative infinity.
    HalfFloor,
    /// To the nearest, and a tie to the even neighbour (banker's rounding).
    HalfEven,
    /// Never: a result that needs rounding is [`Error::RoundingNecessary`](crate::Error::RoundingNecessary).
    Unnecessary,
}
