//! Stripe's amounts (the `stripe` feature).
//!
//! Stripe counts most currencies as ISO 4217 does, with these exceptions, from
//! <https://docs.stripe.com/currencies>: its zero-decimal currencies, which include MGA (two
//! decimals in ISO 4217); ISK and UGX, zero-decimal in ISO 4217, which it takes in hundredths
//! that must be `00`; its three-decimal currencies, whose amounts must end in `0`; and every other
//! currency in two decimals, which IQD and LYD (three in ISO 4217) and CLF and UYW (four) aren't.

use super::{IntoCurrency, Money, Rounding};
use crate::Error;

/// How many decimals Stripe's `amount` has in the currency.
fn stripe_decimals(code: &str) -> u8 {
    match code {
        "BIF" | "CLP" | "DJF" | "GNF" | "JPY" | "KMF" | "KRW" | "MGA" | "PYG" | "RWF" | "VND"
        | "VUV" | "XAF" | "XOF" | "XPF" => 0,
        "BHD" | "JOD" | "KWD" | "OMR" | "TND" => 3,
        _ => 2,
    }
}

/// The smallest amount Stripe charges, in Stripe's units: 100 for ISK and UGX (hundredths that
/// must be `00`), 10 for the three-decimal currencies (whose last digit must be `0`), else 1.
fn stripe_step(code: &str) -> i64 {
    match code {
        "ISK" | "UGX" => 100,
        "BHD" | "JOD" | "KWD" | "OMR" | "TND" => 10,
        _ => 1,
    }
}

impl Money {
    /// The `amount` to send Stripe: 5.00 USD is `500`, 500 JPY is `500`, 5 ISK is `500`.
    ///
    /// ```
    /// use laravel_currency::Money;
    ///
    /// assert_eq!(Money::of("49.00", "USD")?.to_stripe_amount()?, 4900);
    /// assert_eq!(Money::of(5000, "JPY")?.to_stripe_amount()?, 5000);
    /// assert_eq!(Money::of(5, "ISK")?.to_stripe_amount()?, 500);
    /// assert_eq!(Money::of("5.12", "KWD")?.to_stripe_amount()?, 5120);
    /// assert!(Money::of("5.125", "KWD")?.to_stripe_amount().is_err()); // round with for_stripe
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Stripe`] for a currency the application defined, or an amount Stripe can't
    /// charge as it is (round it first with [`Money::for_stripe`]); [`Error::Overflow`].
    pub fn to_stripe_amount(self) -> Result<i64, Error> {
        let (factor, divisor) = self.stripe_scale()?;
        let step = stripe_step(self.currency.code());
        let scaled = i128::from(self.amount) * factor;
        if scaled % divisor != 0 || (scaled / divisor) % i128::from(step) != 0 {
            let unit = Self {
                amount: self.stripe_unit(),
                ..self
            };
            return Err(self.refused(format!(
                "Stripe can't take {self}: it takes {} in steps of {unit}; round it first with money.for_stripe(Rounding::HalfUp)",
                self.currency
            )));
        }
        super::fit(scaled / divisor)
    }

    /// The currency as Stripe writes it, in lowercase: `usd`.
    ///
    /// ```
    /// assert_eq!(laravel_currency::Money::of(1, "USD")?.stripe_currency(), "usd");
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[must_use]
    pub fn stripe_currency(self) -> String {
        self.currency.code().to_ascii_lowercase()
    }

    /// Money from an `amount` and `currency` Stripe sent, such as a webhook's.
    ///
    /// ```
    /// use laravel_currency::Money;
    ///
    /// assert_eq!(Money::from_stripe(4900, "usd")?, Money::of("49.00", "USD")?);
    /// assert_eq!(Money::from_stripe(500, "isk")?, Money::of(5, "ISK")?);
    /// assert_eq!(Money::from_stripe(100, "mga")?, Money::of(100, "MGA")?);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::UnknownCurrency`], [`Error::Stripe`] for an amount that isn't one of Stripe's
    /// (such as `550` ISK), and [`Error::Overflow`].
    pub fn from_stripe(amount: i64, currency: impl IntoCurrency) -> Result<Self, Error> {
        let money = Self::zero(currency)?;
        let (factor, divisor) = money.stripe_scale()?;
        let scaled = i128::from(amount) * divisor;
        if scaled % factor != 0 {
            let code = money.currency;
            return Err(Error::Stripe {
                money: format!("{amount} {}", money.stripe_currency()),
                reason: format!(
                    "Stripe's {code} amount {amount} isn't a whole number of {code}: Stripe sends {code} times {factor}, so its amounts end in {}",
                    "0".repeat(factor.ilog10() as usize)
                ),
            });
        }
        money.with(scaled / factor)
    }

    /// The amount rounded to one Stripe can charge: tens of fils for KWD, whole ariary for MGA.
    ///
    /// ```
    /// use laravel_currency::{Money, Rounding};
    ///
    /// assert_eq!(Money::of("5.125", "KWD")?.for_stripe(Rounding::HalfUp)?.to_string(), "5.130 KWD");
    /// assert_eq!(Money::of("100.50", "MGA")?.for_stripe(Rounding::Down)?.to_string(), "100.00 MGA");
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Stripe`] for a currency the application defined, and [`Error::Overflow`].
    pub fn for_stripe(self, rounding: Rounding) -> Result<Self, Error> {
        let unit = self.stripe_unit();
        self.exact().divide(unit).round(rounding)?.times(unit)
    }

    /// [`allocate`](Money::allocate) for amounts Stripe charges: each part is one, and they add
    /// up to the amount exactly, as refunds of shares of a payment must.
    ///
    /// ```
    /// use laravel_currency::Money;
    ///
    /// let shares = Money::of("10.000", "KWD")?.allocate_for_stripe(&[1, 1, 1])?;
    ///
    /// assert_eq!(shares.iter().map(|share| share.to_string()).collect::<Vec<_>>(),
    ///     ["3.340 KWD", "3.330 KWD", "3.330 KWD"]);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Stripe`] when the amount isn't one Stripe charges, and [`Error::InvalidRatios`].
    pub fn allocate_for_stripe(self, ratios: &[u64]) -> Result<Vec<Self>, Error> {
        self.to_stripe_amount()?;
        self.allocate_in_steps(self.stripe_unit(), ratios)
    }

    /// [`split`](Money::split) for amounts Stripe charges.
    ///
    /// ```
    /// use laravel_currency::Money;
    ///
    /// let shares = Money::of(100, "ISK")?.split_for_stripe(3)?;
    ///
    /// assert_eq!(shares, [Money::of(34, "ISK")?, Money::of(33, "ISK")?, Money::of(33, "ISK")?]);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Stripe`] and [`Error::InvalidRatios`].
    pub fn split_for_stripe(self, parts: usize) -> Result<Vec<Self>, Error> {
        self.allocate_for_stripe(&vec![1; parts])
    }

    /// Stripe's units per minor unit, as `factor / divisor`.
    fn stripe_scale(self) -> Result<(i128, i128), Error> {
        if !self.currency.is_iso() {
            return Err(self.refused(format!(
                "Stripe can't take {self}: {} is the application's own currency, which Stripe doesn't know",
                self.currency
            )));
        }
        let iso = i32::from(self.currency.decimals());
        let stripe = i32::from(stripe_decimals(self.currency.code()));
        let power = 10_i128.pow((stripe - iso).unsigned_abs());
        Ok(if stripe >= iso {
            (power, 1)
        } else {
            (1, power)
        })
    }

    /// The smallest amount Stripe charges, in this money's minor units.
    fn stripe_unit(self) -> i64 {
        let (factor, divisor) = self.stripe_scale().unwrap_or((1, 1));
        let step = i128::from(stripe_step(self.currency.code())) * divisor;
        i64::try_from((step / factor).max(1)).unwrap_or(1)
    }

    fn refused(self, reason: String) -> Error {
        Error::Stripe {
            money: self.to_string(),
            reason,
        }
    }
}
