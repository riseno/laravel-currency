//! Money, currencies, rounding, price lists and formatting.

mod currency;
mod exact;
mod format;
mod iso;
mod prices;
pub(crate) mod ratio;
mod rounding;
#[cfg(feature = "stripe")]
mod stripe;

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::fmt;

use laravel::db;
use laravel::numeric::Decimal;
use num_bigint::BigInt;
use serde::{Deserialize, Serialize};

pub use currency::{Currency, IntoCurrency};
pub use exact::{ExactMoney, IntoNumeric, Numeric};
pub use prices::{Prices, PricesColumns};
pub use rounding::Rounding;

use crate::Error;
use ratio::Ratio;

/// An amount of money: a whole number of the currency's minor units, and the currency.
///
/// `amount` counts minor units as Stripe does: cents for USD, yen for JPY, fils for KWD. Every
/// operation is exact integer arithmetic; one that can round takes a [`Rounding`], and one that
/// meets another currency returns [`Error::CurrencyMismatch`].
///
/// A model field marked `#[embed]` stores it in two columns, `<field>_amount` (a big integer) and
/// `<field>_currency` (the code), and it serializes as `{"amount": 4900, "currency": "USD"}`.
///
/// ```
/// use laravel_currency::{Money, Rounding};
///
/// let price = Money::of("49.00", "USD")?;
///
/// assert_eq!(price.amount, 4900);
/// assert_eq!(price.times(3)?.to_string(), "147.00 USD");
/// assert_eq!(price.multiply("0.0825", Rounding::HalfUp)?.to_string(), "4.04 USD");
/// assert_eq!(serde_json::to_string(&price)?, r#"{"amount":4900,"currency":"USD"}"#);
/// # Ok::<_, Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, db::Embed)]
#[serde(try_from = "Unchecked")]
pub struct Money {
    /// The amount in the currency's minor units: `4900` is 49.00 USD.
    pub amount: i64,
    /// The currency.
    pub currency: Currency,
}

/// Money as JSON carries it, before it's checked into money's range. Its errors name it
/// `Money`, as that's what the input should have been.
#[derive(Deserialize)]
#[serde(rename = "Money")]
struct Unchecked {
    amount: i64,
    currency: Currency,
}

impl TryFrom<Unchecked> for Money {
    type Error = Error;

    fn try_from(json: Unchecked) -> Result<Self, Error> {
        Self::of_minor(json.amount, json.currency)
    }
}

impl Money {
    /// Money from an amount in major units: decimal text such as `"49.99"`, an integer, or a
    /// `Decimal`, with at most as many decimals as the currency has.
    ///
    /// ```
    /// use laravel_currency::{Error, Money};
    ///
    /// assert_eq!(Money::of("49.99", "USD")?.amount, 4999);
    /// assert_eq!(Money::of(5000, "JPY")?.amount, 5000);
    /// assert!(matches!(Money::of("49.999", "USD"), Err(Error::TooPrecise { .. })));
    /// assert!(matches!(Money::of("49,99", "EUR"), Err(Error::InvalidNumber { .. })));
    /// # Ok::<_, Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::UnknownCurrency`], [`Error::InvalidNumber`], [`Error::TooPrecise`] (round with
    /// [`ExactMoney`] first) and [`Error::Overflow`].
    pub fn of(amount: impl IntoNumeric, currency: impl IntoCurrency) -> Result<Self, Error> {
        let currency = currency.into_currency()?;
        let major = amount.into_numeric().0?;
        let minor = major.scale(i32::from(currency.decimals()));
        let Some(minor) = minor.round(Rounding::Unnecessary) else {
            return Err(Error::TooPrecise {
                amount: major.to_exact_string().unwrap_or_default(),
                currency,
                decimals: currency.decimals(),
            });
        };
        Ok(Self {
            amount: narrow(minor)?,
            currency,
        })
    }

    /// Money from an amount in minor units, such as cents or the `amount` Stripe sends.
    ///
    /// ```
    /// use laravel_currency::Money;
    ///
    /// assert_eq!(Money::of_minor(930, "USD")?.to_string(), "9.30 USD");
    /// assert_eq!(Money::of_minor(930, "JPY")?.to_string(), "930 JPY");
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::UnknownCurrency`], and [`Error::Overflow`] for `i64::MIN`, which is outside
    /// money's `-i64::MAX..=i64::MAX`.
    pub fn of_minor(amount: i64, currency: impl IntoCurrency) -> Result<Self, Error> {
        Ok(Self {
            amount: fit(i128::from(amount))?,
            currency: currency.into_currency()?,
        })
    }

    /// No money in the currency.
    ///
    /// ```
    /// use laravel_currency::Money;
    ///
    /// assert!(Money::zero("EUR")?.is_zero());
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::UnknownCurrency`].
    pub fn zero(currency: impl IntoCurrency) -> Result<Self, Error> {
        Self::of_minor(0, currency)
    }

    /// The sum, in the same currency.
    ///
    /// ```
    /// use laravel_currency::{Error, Money};
    ///
    /// let total = Money::of("0.10", "USD")?.add(Money::of("0.20", "USD")?)?;
    /// assert_eq!(total, Money::of("0.30", "USD")?);
    ///
    /// let euros = Money::of("5.00", "EUR")?;
    /// assert!(matches!(total.add(euros), Err(Error::CurrencyMismatch { .. })));
    /// # Ok::<_, Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::CurrencyMismatch`] and [`Error::Overflow`].
    #[allow(
        clippy::should_implement_trait,
        reason = "`+` can't return the currency mismatch"
    )]
    pub fn add(self, other: Self) -> Result<Self, Error> {
        self.same(other)?;
        self.with(i128::from(self.amount) + i128::from(other.amount))
    }

    /// The difference, in the same currency.
    ///
    /// ```
    /// use laravel_currency::Money;
    ///
    /// let change = Money::of("20.00", "USD")?.subtract(Money::of("19.99", "USD")?)?;
    ///
    /// assert_eq!(change.to_string(), "0.01 USD");
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::CurrencyMismatch`] and [`Error::Overflow`].
    pub fn subtract(self, other: Self) -> Result<Self, Error> {
        self.same(other)?;
        self.with(i128::from(self.amount) - i128::from(other.amount))
    }

    /// The amount `quantity` times over, such as three tickets, which never rounds and so takes
    /// no [`Rounding`]. For a rate, a discount or a tax, use [`multiply`](Self::multiply).
    ///
    /// ```
    /// use laravel_currency::Money;
    ///
    /// assert_eq!(Money::of("49.00", "USD")?.times(3)?.to_string(), "147.00 USD");
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Overflow`].
    pub fn times(self, quantity: i64) -> Result<Self, Error> {
        self.with(i128::from(self.amount) * i128::from(quantity))
    }

    /// The amount times a number such as a tax rate, rounded to the minor unit as you say. For a
    /// whole quantity, [`times`](Self::times) needs no rounding.
    ///
    /// ```
    /// use laravel_currency::{Money, Rounding};
    ///
    /// let price = Money::of("19.99", "USD")?;
    ///
    /// assert_eq!(price.multiply("0.0825", Rounding::HalfUp)?.to_string(), "1.65 USD");
    /// assert_eq!(price.multiply("1.5", Rounding::Down)?.to_string(), "29.98 USD");
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::InvalidNumber`], [`Error::RoundingNecessary`] and [`Error::Overflow`].
    pub fn multiply(self, factor: impl IntoNumeric, rounding: Rounding) -> Result<Self, Error> {
        self.exact().multiply(factor).round(rounding)
    }

    /// The amount divided by a number, rounded to the minor unit.
    ///
    /// ```
    /// use laravel_currency::{Money, Rounding};
    ///
    /// assert_eq!(Money::of("10.00", "USD")?.divide(3, Rounding::HalfUp)?.to_string(), "3.33 USD");
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::DivisionByZero`], [`Error::InvalidNumber`], [`Error::RoundingNecessary`] and
    /// [`Error::Overflow`].
    pub fn divide(self, divisor: impl IntoNumeric, rounding: Rounding) -> Result<Self, Error> {
        self.exact().divide(divisor).round(rounding)
    }

    /// The amount as an [`ExactMoney`], to work through several steps and round once.
    ///
    /// ```
    /// use laravel_currency::{Money, Rounding};
    ///
    /// let price = Money::of("100.00", "USD")?;
    /// let each = price.exact().multiply("1.2").divide(7).round(Rounding::HalfEven)?;
    ///
    /// assert_eq!(each.to_string(), "17.14 USD");
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    pub fn exact(self) -> ExactMoney {
        ExactMoney::from_money(self)
    }

    /// Shares the amount by ratios, such as `&[70, 30]`, so the parts add up to it exactly. Each
    /// part is rounded down; the cents left over go one each to the parts that lost the most to
    /// rounding (the earlier part on a tie), and never to a part whose ratio is zero.
    ///
    /// ```
    /// use laravel_currency::Money;
    ///
    /// let parts = Money::of("100.00", "USD")?.allocate(&[70, 30])?;
    /// assert_eq!(parts, [Money::of("70.00", "USD")?, Money::of("30.00", "USD")?]);
    ///
    /// let parts = Money::of("0.10", "USD")?.allocate(&[1, 99])?;
    /// assert_eq!(parts, [Money::of("0.00", "USD")?, Money::of("0.10", "USD")?]);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::InvalidRatios`] when no ratio is above zero.
    pub fn allocate(self, ratios: &[u64]) -> Result<Vec<Self>, Error> {
        self.allocate_in_steps(1, ratios)
    }

    /// Splits the amount into `parts` equal parts, give or take a minor unit, so they add up to
    /// it exactly; the first parts get the minor units left over.
    ///
    /// ```
    /// use laravel_currency::Money;
    ///
    /// let shares: Vec<String> = Money::of("100.00", "USD")?
    ///     .split(3)?
    ///     .iter()
    ///     .map(ToString::to_string)
    ///     .collect();
    ///
    /// assert_eq!(shares, ["33.34 USD", "33.33 USD", "33.33 USD"]);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::InvalidRatios`] for zero parts.
    pub fn split(self, parts: usize) -> Result<Vec<Self>, Error> {
        self.allocate(&vec![1; parts])
    }

    /// Shares `amount / step` steps by `ratios`, so each part is a multiple of `step`.
    pub(crate) fn allocate_in_steps(self, step: i64, ratios: &[u64]) -> Result<Vec<Self>, Error> {
        let total: u128 = ratios.iter().map(|&ratio| u128::from(ratio)).sum();
        if total == 0 {
            return Err(Error::InvalidRatios {
                ratios: format!("{ratios:?}"),
            });
        }
        let steps = u128::from(self.amount.unsigned_abs()) / step.unsigned_abs() as u128;
        let mut shares: Vec<(u128, u128)> = ratios
            .iter()
            .map(|&ratio| {
                let exact = steps * u128::from(ratio);
                (exact / total, exact % total)
            })
            .collect();
        let left = steps - shares.iter().map(|(share, _)| share).sum::<u128>();
        let mut order: Vec<usize> = (0..shares.len()).filter(|&i| ratios[i] > 0).collect();
        // Stable, so a tie goes to the earlier part.
        order.sort_by(|&a, &b| shares[b].1.cmp(&shares[a].1));
        for &index in order.iter().take(left as usize) {
            shares[index].0 += 1;
        }
        let sign = if self.amount < 0 { -1 } else { 1 };
        shares
            .into_iter()
            .map(|(share, _)| self.with(sign * share as i128 * i128::from(step)))
            .collect()
    }

    /// The total of some amounts in one currency.
    ///
    /// ```
    /// use laravel_currency::Money;
    ///
    /// let lines = [Money::of("19.99", "USD")?, Money::of("5.01", "USD")?];
    ///
    /// assert_eq!(Money::sum(&lines)?.to_string(), "25.00 USD");
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Empty`] for no amounts (start from [`Money::zero`] when the list may be empty),
    /// [`Error::CurrencyMismatch`] and [`Error::Overflow`].
    pub fn sum<I>(amounts: I) -> Result<Self, Error>
    where
        I: IntoIterator,
        I::Item: Borrow<Self>,
    {
        Self::fold(amounts, "sum", Self::add)
    }

    /// The smallest of some amounts in one currency.
    ///
    /// ```
    /// use laravel_currency::Money;
    ///
    /// let bids = [Money::of(30, "EUR")?, Money::of(25, "EUR")?];
    ///
    /// assert_eq!(Money::min(&bids)?, Money::of(25, "EUR")?);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Empty`] and [`Error::CurrencyMismatch`].
    pub fn min<I>(amounts: I) -> Result<Self, Error>
    where
        I: IntoIterator,
        I::Item: Borrow<Self>,
    {
        Self::fold(amounts, "find the smallest of", |least, next| {
            Ok(if next.less_than(least)? { next } else { least })
        })
    }

    /// The largest of some amounts in one currency.
    ///
    /// ```
    /// use laravel_currency::Money;
    ///
    /// let bids = [Money::of(30, "EUR")?, Money::of(25, "EUR")?];
    ///
    /// assert_eq!(Money::max(&bids)?, Money::of(30, "EUR")?);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Empty`] and [`Error::CurrencyMismatch`].
    pub fn max<I>(amounts: I) -> Result<Self, Error>
    where
        I: IntoIterator,
        I::Item: Borrow<Self>,
    {
        Self::fold(amounts, "find the largest of", |most, next| {
            Ok(if next.greater_than(most)? { next } else { most })
        })
    }

    /// The amount without its sign.
    ///
    /// ```
    /// use laravel_currency::Money;
    ///
    /// assert_eq!(Money::of("-5.00", "USD")?.abs(), Money::of("5.00", "USD")?);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[must_use]
    pub fn abs(self) -> Self {
        Self {
            amount: self.amount.saturating_abs(),
            ..self
        }
    }

    /// The amount with its sign turned over, as for a refund.
    ///
    /// ```
    /// use laravel_currency::Money;
    ///
    /// assert_eq!(Money::of("5.00", "USD")?.negate().to_string(), "-5.00 USD");
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[must_use]
    pub fn negate(self) -> Self {
        Self {
            amount: self.amount.saturating_neg(),
            ..self
        }
    }

    /// Whether the amount is zero.
    ///
    /// ```
    /// assert!(laravel_currency::Money::of("0.00", "USD")?.is_zero());
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[must_use]
    pub fn is_zero(self) -> bool {
        self.amount == 0
    }

    /// Whether the amount is above zero.
    ///
    /// ```
    /// assert!(laravel_currency::Money::of("0.01", "USD")?.is_positive());
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[must_use]
    pub fn is_positive(self) -> bool {
        self.amount > 0
    }

    /// Whether the amount is below zero.
    ///
    /// ```
    /// assert!(laravel_currency::Money::of("-0.01", "USD")?.is_negative());
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[must_use]
    pub fn is_negative(self) -> bool {
        self.amount < 0
    }

    /// How the amount compares with another in the same currency.
    ///
    /// ```
    /// use std::cmp::Ordering;
    /// use laravel_currency::Money;
    ///
    /// let price = Money::of("10.00", "USD")?;
    ///
    /// assert_eq!(price.compare(Money::of("9.99", "USD")?)?, Ordering::Greater);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::CurrencyMismatch`]: comparing 5 USD with 4 EUR needs a rate.
    pub fn compare(self, other: Self) -> Result<Ordering, Error> {
        self.same(other)?;
        Ok(self.amount.cmp(&other.amount))
    }

    /// Whether the amount is more than another in the same currency.
    ///
    /// ```
    /// use laravel_currency::Money;
    ///
    /// assert!(Money::of(10, "USD")?.greater_than(Money::of(9, "USD")?)?);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::CurrencyMismatch`].
    pub fn greater_than(self, other: Self) -> Result<bool, Error> {
        Ok(self.compare(other)?.is_gt())
    }

    /// Whether the amount is at least another in the same currency.
    ///
    /// ```
    /// use laravel_currency::Money;
    ///
    /// assert!(Money::of(10, "USD")?.greater_than_or_equal(Money::of(10, "USD")?)?);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::CurrencyMismatch`].
    pub fn greater_than_or_equal(self, other: Self) -> Result<bool, Error> {
        Ok(self.compare(other)?.is_ge())
    }

    /// Whether the amount is less than another in the same currency.
    ///
    /// ```
    /// use laravel_currency::Money;
    ///
    /// assert!(Money::of(9, "USD")?.less_than(Money::of(10, "USD")?)?);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::CurrencyMismatch`].
    pub fn less_than(self, other: Self) -> Result<bool, Error> {
        Ok(self.compare(other)?.is_lt())
    }

    /// Whether the amount is at most another in the same currency.
    ///
    /// ```
    /// use laravel_currency::Money;
    ///
    /// assert!(Money::of(10, "USD")?.less_than_or_equal(Money::of(10, "USD")?)?);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::CurrencyMismatch`].
    pub fn less_than_or_equal(self, other: Self) -> Result<bool, Error> {
        Ok(self.compare(other)?.is_le())
    }

    /// The amount in major units, as a `Decimal` with the currency's decimals: `49.00`.
    ///
    /// ```
    /// use laravel_currency::Money;
    ///
    /// assert_eq!(Money::of_minor(4900, "USD")?.to_decimal().to_string(), "49.00");
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[must_use]
    pub fn to_decimal(self) -> Decimal {
        self.major()
            .parse()
            .expect("an integer's digits are a decimal")
    }

    /// The amount in major units as plain text, such as `-49.00`.
    pub(crate) fn major(self) -> String {
        ratio::decimal_string(
            &BigInt::from(self.amount),
            u32::from(self.currency.decimals()),
        )
    }

    pub(crate) fn same(self, other: Self) -> Result<(), Error> {
        if self.currency == other.currency {
            Ok(())
        } else {
            Err(Error::CurrencyMismatch {
                expected: self.currency,
                found: other.currency,
            })
        }
    }

    /// The same currency with `amount`, if it fits.
    pub(crate) fn with(self, amount: i128) -> Result<Self, Error> {
        Ok(Self {
            amount: fit(amount)?,
            currency: self.currency,
        })
    }

    pub(crate) fn ratio(self) -> Ratio {
        Ratio::int(self.amount)
    }

    fn fold<I>(
        amounts: I,
        operation: &'static str,
        mut step: impl FnMut(Self, Self) -> Result<Self, Error>,
    ) -> Result<Self, Error>
    where
        I: IntoIterator,
        I::Item: Borrow<Self>,
    {
        let mut amounts = amounts.into_iter().map(|money| *money.borrow());
        let first = amounts.next().ok_or(Error::Empty { operation })?;
        amounts.try_fold(first, &mut step)
    }
}

/// Money holds `-i64::MAX..=i64::MAX` minor units, so `abs` and `negate` never overflow.
pub(crate) fn fit(amount: i128) -> Result<i64, Error> {
    i64::try_from(amount)
        .ok()
        .filter(|&amount| amount != i64::MIN)
        .ok_or(Error::Overflow)
}

fn narrow(amount: BigInt) -> Result<i64, Error> {
    fit(i128::try_from(amount).map_err(|_| Error::Overflow)?)
}

/// The amount in major units and the code, such as `49.00 USD` or `5000 JPY`: for logs and
/// machines. [`Money::format`] is for people.
impl fmt::Display for Money {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.major(), self.currency)
    }
}

impl fmt::Debug for Money {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Money({self})")
    }
}

#[cfg(test)]
mod tests;
