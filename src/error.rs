use laravel::errors::Status;
use laravel::time::civil::Date;

use crate::Currency;

/// Why money, a currency or a rate was refused. Each message says what to do next.
///
/// Money's own operations return it directly, so you can match on it; the async ones (rates,
/// conversions) return a `laravel::Error` that carries it, which [`Error::from_laravel`] gets
/// back. Returned from a handler with `?`, a refusal of input (an unknown currency, an amount
/// that isn't a number) answers `422`, a missing rate `503`, a provider's failure `502`, and the
/// rest `500`.
///
/// ```
/// use laravel_currency::{Error, Money};
///
/// let usd = Money::of("49.00", "USD")?;
/// let eur = Money::of("45.00", "EUR")?;
///
/// assert!(matches!(usd.add(eur), Err(Error::CurrencyMismatch { .. })));
/// # Ok::<_, Error>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Status)]
#[non_exhaustive]
pub enum Error {
    /// The code isn't an ISO 4217 currency or one the application defined.
    #[error(
        "Unknown currency `{code}`: use an ISO 4217 code such as USD, or define your own first with Currency::define(\"{code}\", 2)."
    )]
    #[status(422)]
    UnknownCurrency { code: String },

    /// A currency of the application's own has a code that can't be one.
    #[error(
        "`{code}` can't be a currency code: use 3 to 8 capital letters or digits, such as PTS, and not an ISO 4217 code."
    )]
    InvalidCurrencyCode { code: String },

    /// The currency was defined before with other decimals.
    #[error(
        "{code} is already defined with {decimals} decimals: define each currency once, in one place, such as your service provider."
    )]
    CurrencyConflict { code: String, decimals: u8 },

    /// The text isn't a plain decimal number.
    #[error(
        "`{text}` isn't a number: write it like 19.99, with a dot, no thousands separators and no exponent."
    )]
    #[status(422)]
    InvalidNumber { text: String },

    /// The amount has more decimals than the currency's minor unit.
    #[error(
        "{amount} has more decimals than {currency}'s {decimals}: round it first, with ExactMoney::of(\"{amount}\", \"{currency}\")?.round(Rounding::HalfUp)."
    )]
    #[status(422)]
    TooPrecise {
        amount: String,
        currency: Currency,
        decimals: u8,
    },

    /// Two amounts in different currencies met.
    #[error(
        "Can't mix {expected} and {found}: convert the {found} amount first, with money.convert(\"{expected}\", Rounding::HalfEven).await."
    )]
    CurrencyMismatch { expected: Currency, found: Currency },

    /// The result doesn't fit in an `i64` of minor units.
    #[error(
        "The amount is too large: money holds up to 9,223,372,036,854,775,807 minor units, which is 92,233,720,368,547,758.07 in a currency with 2 decimals."
    )]
    #[status(422)]
    Overflow,

    /// A division by zero.
    #[error("Can't divide money by zero: check the divisor first.")]
    DivisionByZero,

    /// `Rounding::Unnecessary` met an amount that needs rounding.
    #[error(
        "{amount} {currency} needs rounding to fit {currency}'s minor unit: pick a rounding other than Rounding::Unnecessary, such as Rounding::HalfUp."
    )]
    RoundingNecessary { amount: String, currency: Currency },

    /// `allocate` was given no ratio above zero, or `split` zero parts.
    #[error(
        "Can't share money by {ratios}: give at least one ratio above zero, or split into one part or more."
    )]
    InvalidRatios { ratios: String },

    /// `sum`, `min` or `max` was given no amounts.
    #[error(
        "There's no amount to {operation}: start from Money::zero(currency) when the list may be empty."
    )]
    Empty { operation: &'static str },

    /// No stored rate from the providers in use converts between the two currencies on that
    /// date. `providers` names them, such as `ecb or fake`.
    #[error(
        "No {base} to {quote} rate from {providers} is known on {date}{}: run `currency:refresh` (with --date for a past date), or add a provider that quotes both.",
        older(*max_age)
    )]
    #[status(503)]
    NoRate {
        base: Currency,
        quote: Currency,
        date: Date,
        max_age: i64,
        providers: String,
    },

    /// A rate provider couldn't be reached, or answered with an error.
    #[error("The `{provider}` rate provider failed: {message}")]
    #[status(502)]
    Provider { provider: String, message: String },

    /// A setting the package can't work with, such as a `CURRENCY_MAX_RATE_AGE` of 3651, or an
    /// argument such as a `--provider` the application doesn't have. `setting` names it; booting
    /// fails with the settings'.
    #[error("{message}")]
    Config { setting: String, message: String },

    /// Stripe can't take this amount or currency as it is, or sent an amount that isn't one of
    /// its own. `money` is what was refused, `reason` the whole message.
    #[error("{reason}")]
    Stripe { money: String, reason: String },
}

/// How far back a lookup looked, for [`Error::NoRate`].
fn older(max_age: i64) -> String {
    if max_age == 0 {
        ", and CURRENCY_MAX_RATE_AGE=0 allows no older rate".to_owned()
    } else {
        format!(" or in the {max_age} days before")
    }
}

impl Error {
    /// The error of a setting that's wrong, as `message` says.
    pub(crate) fn config(setting: &str, message: impl Into<String>) -> Self {
        Self::Config {
            setting: setting.to_owned(),
            message: message.into(),
        }
    }

    /// The package's error inside a `laravel::Error`, as the async calls return it.
    ///
    /// ```
    /// use laravel_currency::{Error, Money};
    ///
    /// let error: laravel::Error = Money::of("19,99", "EUR").unwrap_err().into();
    ///
    /// assert!(matches!(Error::from_laravel(&error), Some(Error::InvalidNumber { .. })));
    /// ```
    #[must_use]
    pub fn from_laravel(error: &laravel::Error) -> Option<&Self> {
        error.downcast_ref::<Self>()
    }
}
