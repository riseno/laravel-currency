//! Where exchange rates come from: the European Central Bank, Open Exchange Rates, Fixer, a fake
//! for tests, or a provider of your own.

mod ecb;
mod fake;
mod fixer;
mod open_exchange_rates;

use std::collections::BTreeMap;
use std::sync::Arc;

use laravel::numeric::Decimal;
use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};

pub use ecb::Ecb;
pub use fake::FakeProvider;
pub use fixer::Fixer;
pub use open_exchange_rates::OpenExchangeRates;

use crate::{Currency, CurrencyConfig, Error};

/// A source of exchange rates. `currency:refresh` asks each provider for its rates and stores
/// them under its [`name`](Self::name).
///
/// ```
/// use laravel::time::civil::Date;
/// use laravel_currency::{RateProvider, RateTable};
///
/// /// Our treasury's fixed rates.
/// struct Treasury;
///
/// #[laravel_currency::async_trait]
/// impl RateProvider for Treasury {
///     fn name(&self) -> &str {
///         "treasury"
///     }
///
///     async fn fetch(&self, date: Option<Date>) -> laravel::Result<RateTable> {
///         let date = date.unwrap_or_else(laravel::time::today);
///         Ok(RateTable::new(date, "USD")?.rate("PTS", "100")?)
///     }
/// }
/// ```
#[async_trait::async_trait]
pub trait RateProvider: Send + Sync + 'static {
    /// The name its rates are stored under, such as `ecb`.
    fn name(&self) -> &str;

    /// The rates in force on `date`, or the latest when it's `None`. A provider that publishes on
    /// working days only answers a weekend with the Friday before, under the Friday's date.
    ///
    /// # Errors
    ///
    /// [`Error::Provider`] when the provider can't be reached or refuses.
    async fn fetch(&self, date: Option<Date>) -> laravel::Result<RateTable>;
}

/// A provider's rates on one date: how much of each quote currency one unit of `base` buys.
///
/// ```
/// use laravel::time::civil::date;
/// use laravel_currency::RateTable;
///
/// let table = RateTable::new(date(2026, 12, 10), "EUR")?.rate("USD", "1.0855")?;
///
/// assert_eq!(table.rates.len(), 1);
/// # Ok::<_, laravel_currency::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct RateTable {
    /// The date the provider published the rates for.
    pub date: Date,
    /// The currency the rates are quoted against.
    pub base: Currency,
    /// Each quote currency and how much of it one unit of `base` buys.
    pub rates: BTreeMap<Currency, Decimal>,
}

impl RateTable {
    /// An empty table for `date` and `base`.
    ///
    /// ```
    /// use laravel::time::civil::date;
    ///
    /// let table = laravel_currency::RateTable::new(date(2026, 12, 10), "EUR")?;
    ///
    /// assert!(table.rates.is_empty());
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::UnknownCurrency`].
    pub fn new(date: Date, base: &str) -> Result<Self, Error> {
        Ok(Self {
            date,
            base: Currency::of(base)?,
            rates: BTreeMap::new(),
        })
    }

    /// The table with one more rate, given as decimal text.
    ///
    /// ```
    /// use laravel::time::civil::date;
    ///
    /// let table = laravel_currency::RateTable::new(date(2026, 12, 10), "EUR")?
    ///     .rate("USD", "1.0855")?
    ///     .rate("JPY", "174.98")?;
    ///
    /// assert_eq!(table.rates.len(), 2);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::UnknownCurrency`], and [`Error::InvalidNumber`] for a rate the rates table can't
    /// hold as it is: one that isn't above zero at 12 decimals, or is 10^18 or more.
    pub fn rate(mut self, quote: &str, rate: &str) -> Result<Self, Error> {
        let quote = Currency::of(quote)?;
        let value = parse_rate(rate).ok_or_else(|| Error::InvalidNumber {
            text: rate.to_owned(),
        })?;
        self.rates.insert(quote, value);
        Ok(self)
    }

    /// Adds the rates whose currencies are known and that the rates table holds, and skips the
    /// rest, as a provider's feed lists codes such as BTC that aren't currencies here.
    pub(crate) fn known<'a>(mut self, rates: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        for (quote, rate) in rates {
            if let (Ok(quote), Some(value)) = (Currency::of(quote), parse_rate(rate))
                && quote != self.base
            {
                self.rates.insert(quote, value);
            }
        }
        self
    }
}

fn parse_rate(rate: &str) -> Option<Decimal> {
    rate.trim().parse::<Decimal>().ok().filter(storable)
}

/// Whether the rates table holds `rate` as a rate: above zero at the 12 decimals it keeps, which
/// round half-even, so above half of the last one (a smaller rate would be kept as zero and
/// convert any amount to nothing), and below 10^18.
pub(crate) fn storable(rate: &Decimal) -> bool {
    let half_a_decimal: Decimal = "0.0000000000005".parse().expect("a decimal");
    *rate > half_a_decimal && *rate < Decimal::from(10_i64.pow(18))
}

/// The providers rates are fetched from and looked up in: those given to the service provider,
/// or else those `CURRENCY_PROVIDERS` names.
#[derive(Clone, Default)]
pub(crate) struct Providers(pub(crate) Vec<Arc<dyn RateProvider>>);

impl Providers {
    pub(crate) fn from_config(config: &CurrencyConfig) -> Result<Self, Error> {
        let named: Vec<&str> = config
            .providers
            .iter()
            .map(|name| name.trim())
            .filter(|name| !name.is_empty())
            .collect();
        let named = if named.is_empty() { vec!["ecb"] } else { named };
        named
            .into_iter()
            .map(|name| -> Result<Arc<dyn RateProvider>, Error> {
                let missing = |variable: &str| {
                    Error::config(
                        variable,
                        format!("{variable} isn't set: set it to use the {name} provider, or take {name} out of CURRENCY_PROVIDERS."),
                    )
                };
                Ok(match name {
                    "ecb" => Arc::new(Ecb::new()),
                    "open_exchange_rates" => Arc::new(OpenExchangeRates::new(
                        config
                            .open_exchange_rates_app_id
                            .clone()
                            .ok_or_else(|| missing("OPEN_EXCHANGE_RATES_APP_ID"))?,
                    )),
                    "fixer" => {
                        let key = config
                            .fixer_access_key
                            .clone()
                            .ok_or_else(|| missing("FIXER_ACCESS_KEY"))?;
                        let url = config.fixer_url.trim();
                        if url.to_ascii_lowercase().starts_with("http://") && !config.fixer_allow_http {
                            return Err(Error::config(
                                "FIXER_URL",
                                "FIXER_URL is http://, which sends the access key in the clear and lets anyone on the way change the rates: use https:// (a paid plan), the ECB (free, over https), or set FIXER_ALLOW_HTTP=true to accept the risk.",
                            ));
                        }
                        Arc::new(Fixer::new(key).url(url))
                    }
                    other => {
                        return Err(Error::config(
                            "CURRENCY_PROVIDERS",
                            format!("CURRENCY_PROVIDERS lists `{other}`, which isn't a provider: use ecb, open_exchange_rates or fixer, or give your own to CurrencyServiceProvider::provider."),
                        ));
                    }
                })
            })
            .collect::<Result<_, _>>()
            .map(Self)
    }
}

impl Providers {
    /// The providers' names for a message, such as `ecb, fixer or fake`.
    pub(crate) fn names(&self) -> String {
        let names: Vec<&str> = self.0.iter().map(|provider| provider.name()).collect();
        match names.split_last() {
            Some((last, [])) => (*last).to_owned(),
            Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
            None => "no provider".to_owned(),
        }
    }
}

/// A failed request or an answer that can't be read, as an [`Error::Provider`].
pub(crate) fn failed(provider: &str, message: impl std::fmt::Display) -> laravel::Error {
    Error::Provider {
        provider: provider.to_owned(),
        message: message.to_string(),
    }
    .into()
}

/// A date as providers write it, `2026-12-10`.
pub(crate) fn parse_date(provider: &str, text: &str) -> laravel::Result<Date> {
    text.parse()
        .map_err(|_| failed(provider, format!("`{text}` isn't a date")))
}

#[cfg(test)]
mod tests {
    use laravel::time::civil::date;

    use super::*;

    #[test]
    fn rates_are_taken_only_when_the_rates_table_holds_them_as_they_are() {
        let table = || RateTable::new(date(2026, 12, 10), "EUR").unwrap();
        // Twelve decimals hold 0.000000000001; less is stored as zero, and 10^18 doesn't fit.
        assert!(table().rate("USD", "0.000000000001").is_ok());
        assert!(
            table()
                .rate("USD", "999999999999999999.999999999999")
                .is_ok()
        );
        for rate in [
            "0",
            "-1",
            "0.0000000000004",
            "0.0000000000005",
            "1e-13",
            "1000000000000000000",
            "1e400",
        ] {
            assert!(
                matches!(table().rate("USD", rate), Err(Error::InvalidNumber { .. })),
                "{rate}"
            );
            assert!(table().known([("USD", rate)]).rates.is_empty(), "{rate}");
        }
    }

    #[test]
    fn keys_stay_out_of_debug_output() {
        let config = CurrencyConfig {
            open_exchange_rates_app_id: Some("oxr-secret".to_owned()),
            fixer_access_key: Some("fixer-secret".to_owned()),
            ..CurrencyConfig::default()
        };
        let shown = format!(
            "{config:?} {:?} {:?}",
            OpenExchangeRates::new("oxr-secret"),
            Fixer::new("fixer-secret")
        );
        assert!(!shown.contains("secret"), "{shown}");
        assert!(shown.contains("[redacted]"), "{shown}");
    }
}
