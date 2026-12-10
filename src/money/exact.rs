use laravel::numeric::Decimal;

use super::ratio::Ratio;
use super::{Currency, IntoCurrency, Money, Rounding, fit};
use crate::Error;

/// A number for money: an integer, decimal text such as `"0.0825"`, or a [`Decimal`]. Never a
/// float, so `0.1` can't arrive as `0.1000000000000000055`.
///
/// You don't name it: [`Money::of`], [`Money::multiply`] and [`Money::divide`] take anything
/// that's [`IntoNumeric`]. Text that isn't a plain decimal is [`Error::InvalidNumber`] when the
/// operation runs.
///
/// ```
/// use laravel::numeric::Decimal;
/// use laravel_currency::{Money, Rounding};
///
/// let rate: Decimal = "1.5".parse()?;
/// let price = Money::of("10.00", "USD")?;
///
/// assert_eq!(price.multiply(rate, Rounding::HalfUp)?, price.multiply("1.5", Rounding::HalfUp)?);
/// # Ok::<_, Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug)]
pub struct Numeric(pub(crate) Result<Ratio, Error>);

/// What money's constructors and arithmetic take as a number: `i8`..`i128`, `u8`..`u128`,
/// `isize`, `usize`, `&str`, `String`, `&String`, `Decimal` and `&Decimal`. A float doesn't
/// compile, with a message that says what to pass instead:
///
/// ```compile_fail
/// let price = laravel_currency::Money::of(49.99_f64, "USD"); // pass "49.99"
/// ```
///
/// ```
/// fn price(amount: impl laravel_currency::IntoNumeric) -> laravel_currency::Money {
///     laravel_currency::Money::of(amount, "USD").unwrap()
/// }
///
/// assert_eq!(price("49.99"), price("49.99".parse::<laravel::numeric::Decimal>().unwrap()));
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` isn't a number money takes: pass decimal text such as \"49.99\", an integer, or a Decimal",
    label = "money never takes a float",
    note = "a float can't hold 49.99 exactly, so money takes the digits instead"
)]
pub trait IntoNumeric {
    /// The number, or the reason it isn't one, which the operation returns.
    fn into_numeric(self) -> Numeric;
}

impl IntoNumeric for Numeric {
    fn into_numeric(self) -> Numeric {
        self
    }
}

macro_rules! integers {
    ($($kind:ty),+) => { $(
        impl IntoNumeric for $kind {
            fn into_numeric(self) -> Numeric {
                Numeric(Ok(Ratio::int(self)))
            }
        }
    )+ };
}

integers!(
    i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize
);

impl IntoNumeric for &str {
    fn into_numeric(self) -> Numeric {
        Numeric(Ratio::parse(self).ok_or_else(|| Error::InvalidNumber {
            text: self.to_owned(),
        }))
    }
}

impl IntoNumeric for String {
    fn into_numeric(self) -> Numeric {
        self.as_str().into_numeric()
    }
}

impl IntoNumeric for &String {
    fn into_numeric(self) -> Numeric {
        self.as_str().into_numeric()
    }
}

impl IntoNumeric for &Decimal {
    fn into_numeric(self) -> Numeric {
        Numeric(Ratio::decimal(self).ok_or_else(|| Error::InvalidNumber {
            text: self.to_string(),
        }))
    }
}

impl IntoNumeric for Decimal {
    fn into_numeric(self) -> Numeric {
        (&self).into_numeric()
    }
}

/// An amount that hasn't been rounded yet: an exact fraction of a currency's minor unit, for
/// working through several steps and rounding once at the end.
///
/// Start one with [`Money::exact`] or [`ExactMoney::of`]. Nothing in the chain rounds, so a
/// third times three is exactly the whole again. A mistake in the chain (decimal text that isn't
/// a number, a division by zero, money in another currency) comes out of [`round`](Self::round),
/// so the chain needs one `?`.
///
/// ```
/// use laravel_currency::{Money, Rounding};
///
/// let bill = Money::of("100.00", "USD")?;
///
/// // A third of the bill, then two of those thirds, rounded once: 66.67, not 66.66.
/// let two_thirds = bill.exact().divide(3).multiply(2).round(Rounding::HalfUp)?;
/// assert_eq!(two_thirds.to_string(), "66.67 USD");
/// # Ok::<_, laravel_currency::Error>(())
/// ```
#[derive(Clone, Debug)]
#[must_use = "an ExactMoney is a value: round it to get Money"]
pub struct ExactMoney {
    /// In minor units of `currency`.
    value: Result<Ratio, Error>,
    currency: Currency,
}

impl ExactMoney {
    /// An amount in major units with as many decimals as you need, such as a per-unit price of
    /// `0.000015` dollars.
    ///
    /// ```
    /// use laravel_currency::{ExactMoney, Rounding};
    ///
    /// let per_token = ExactMoney::of("0.000015", "USD")?;
    ///
    /// assert_eq!(per_token.multiply(12_345).round(Rounding::Up)?.to_string(), "0.19 USD");
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::UnknownCurrency`]. A number that isn't one comes out of `round`.
    pub fn of(amount: impl IntoNumeric, currency: impl IntoCurrency) -> Result<Self, Error> {
        let currency = currency.into_currency()?;
        let value = amount
            .into_numeric()
            .0
            .map(|major| major.scale(i32::from(currency.decimals())));
        Ok(Self { value, currency })
    }

    pub(crate) fn from_ratio(minor: Ratio, currency: Currency) -> Self {
        Self {
            value: Ok(minor),
            currency,
        }
    }

    pub(crate) fn from_money(money: Money) -> Self {
        Self {
            value: Ok(Ratio::int(money.amount)),
            currency: money.currency,
        }
    }

    /// The currency.
    ///
    /// ```
    /// use laravel_currency::Money;
    ///
    /// assert_eq!(Money::of(1, "EUR")?.exact().currency().code(), "EUR");
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    pub fn currency(&self) -> Currency {
        self.currency
    }

    /// Adds money, exact or not, in the same currency.
    ///
    /// ```
    /// use laravel_currency::{Money, Rounding};
    ///
    /// let price = Money::of("10.00", "USD")?;
    /// let total = price.exact().multiply("1.0825").add(Money::of("4.95", "USD")?);
    ///
    /// assert_eq!(total.round(Rounding::HalfUp)?.to_string(), "15.78 USD");
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[allow(
        clippy::should_implement_trait,
        reason = "money's `add` is a method, as `+` can't return the currency mismatch"
    )]
    pub fn add(self, other: impl Into<ExactMoney>) -> Self {
        self.combine(other.into(), |left, right| left.add(right))
    }

    /// Subtracts money, exact or not, in the same currency.
    ///
    /// ```
    /// use laravel_currency::{Money, Rounding};
    ///
    /// let rest = Money::of("10.00", "USD")?.exact().subtract(Money::of("0.01", "USD")?);
    ///
    /// assert_eq!(rest.round(Rounding::Unnecessary)?.to_string(), "9.99 USD");
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    pub fn subtract(self, other: impl Into<ExactMoney>) -> Self {
        self.combine(other.into(), |left, right| left.sub(right))
    }

    /// Multiplies by a number, exactly.
    ///
    /// ```
    /// use laravel_currency::{Money, Rounding};
    ///
    /// let tax = Money::of("19.99", "USD")?.exact().multiply("0.0825");
    ///
    /// assert_eq!(tax.round(Rounding::HalfEven)?.to_string(), "1.65 USD");
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    pub fn multiply(mut self, factor: impl IntoNumeric) -> Self {
        let factor = factor.into_numeric().0;
        self.value = self.value.and_then(|value| Ok(value.mul(&factor?)));
        self
    }

    /// Divides by a number, exactly.
    ///
    /// ```
    /// use laravel_currency::{Error, Money, Rounding};
    ///
    /// let share = Money::of("10.00", "USD")?.exact().divide(4);
    /// assert_eq!(share.round(Rounding::Unnecessary)?.to_string(), "2.50 USD");
    ///
    /// let nothing = Money::of("10.00", "USD")?.exact().divide(0);
    /// assert_eq!(nothing.round(Rounding::HalfUp), Err(Error::DivisionByZero));
    /// # Ok::<_, Error>(())
    /// ```
    pub fn divide(mut self, divisor: impl IntoNumeric) -> Self {
        let divisor = divisor.into_numeric().0;
        self.value = self
            .value
            .and_then(|value| value.div(&divisor?).ok_or(Error::DivisionByZero));
        self
    }

    /// Rounds to the currency's minor unit, once.
    ///
    /// ```
    /// use laravel_currency::{Money, Rounding};
    ///
    /// let third = Money::of("1.00", "USD")?.exact().divide(3);
    ///
    /// assert_eq!(third.clone().round(Rounding::Up)?.to_string(), "0.34 USD");
    /// assert_eq!(third.round(Rounding::Down)?.to_string(), "0.33 USD");
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// The first mistake in the chain; [`Error::RoundingNecessary`] when `Rounding::Unnecessary`
    /// meets a fraction; [`Error::Overflow`] when the result doesn't fit.
    pub fn round(self, rounding: Rounding) -> Result<Money, Error> {
        let currency = self.currency;
        let value = self.value?;
        let minor = value
            .round(rounding)
            .ok_or_else(|| Error::RoundingNecessary {
                amount: value
                    .scale(-i32::from(currency.decimals()))
                    .to_decimal_string(u32::from(currency.decimals()) + 6),
                currency,
            })?;
        let amount = i128::try_from(minor).map_err(|_| Error::Overflow)?;
        Ok(Money {
            amount: fit(amount)?,
            currency,
        })
    }

    fn combine(mut self, other: Self, apply: impl FnOnce(&Ratio, &Ratio) -> Ratio) -> Self {
        if other.currency != self.currency {
            self.value = self.value.and(Err(Error::CurrencyMismatch {
                expected: self.currency,
                found: other.currency,
            }));
            return self;
        }
        self.value = match (self.value, other.value) {
            (Ok(left), Ok(right)) => Ok(apply(&left, &right)),
            (Err(error), _) | (_, Err(error)) => Err(error),
        };
        self
    }
}

impl From<Money> for ExactMoney {
    fn from(money: Money) -> Self {
        Self::from_money(money)
    }
}

impl From<&Money> for ExactMoney {
    fn from(money: &Money) -> Self {
        Self::from_money(*money)
    }
}
