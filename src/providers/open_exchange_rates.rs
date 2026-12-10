use std::collections::BTreeMap;
use std::fmt;

use laravel::http::client;
use laravel::time::civil::Date;
use laravel::time::{Timestamp, tz::TimeZone};
use serde::Deserialize;
use serde_json::value::RawValue;

use super::{RateProvider, RateTable, failed};

const API: &str = "https://openexchangerates.org/api";

/// Open Exchange Rates: about 170 currencies against USD, hourly, with an app id
/// (`OPEN_EXCHANGE_RATES_APP_ID`; the free plan allows 1,000 requests a month). Stored as
/// `open_exchange_rates`.
///
/// ```
/// use laravel_currency::{OpenExchangeRates, RateProvider};
///
/// assert_eq!(OpenExchangeRates::new("app-id").name(), "open_exchange_rates");
/// ```
#[derive(Clone)]
pub struct OpenExchangeRates {
    app_id: String,
}

impl fmt::Debug for OpenExchangeRates {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenExchangeRates")
            .field("app_id", &"[redacted]")
            .finish()
    }
}

impl OpenExchangeRates {
    /// The provider with your app id.
    ///
    /// ```
    /// let provider = laravel_currency::OpenExchangeRates::new("your-app-id");
    /// ```
    #[must_use]
    pub fn new(app_id: impl Into<String>) -> Self {
        Self {
            app_id: app_id.into(),
        }
    }
}

#[derive(Deserialize)]
struct Answer<'a> {
    timestamp: Option<i64>,
    base: Option<&'a str>,
    #[serde(borrow)]
    rates: Option<BTreeMap<&'a str, &'a RawValue>>,
    description: Option<&'a str>,
}

#[async_trait::async_trait]
impl RateProvider for OpenExchangeRates {
    fn name(&self) -> &str {
        "open_exchange_rates"
    }

    async fn fetch(&self, date: Option<Date>) -> laravel::Result<RateTable> {
        let path = match date {
            None => "latest.json".to_owned(),
            Some(date) => format!("historical/{date}.json"),
        };
        let response = client::get(format!("{API}/{path}"))
            .query([("app_id", self.app_id.as_str())])
            .await?;
        parse(&response.text(), date)
    }
}

pub(crate) fn parse(body: &str, date: Option<Date>) -> laravel::Result<RateTable> {
    let name = "open_exchange_rates";
    let answer: Answer<'_> = serde_json::from_str(body)
        .map_err(|error| failed(name, format!("its answer couldn't be read: {error}")))?;
    let (Some(base), Some(rates)) = (answer.base, answer.rates) else {
        return Err(failed(
            name,
            answer.description.unwrap_or("it answered without rates"),
        ));
    };
    let date = match (date, answer.timestamp) {
        (Some(date), _) => date,
        (None, Some(seconds)) => Timestamp::from_second(seconds)
            .map_err(|error| failed(name, error))?
            .to_zoned_datetime(TimeZone::UTC)
            .date(),
        (None, None) => return Err(failed(name, "it answered without a timestamp")),
    };
    Ok(RateTable::new(date, base)?.known(rates.iter().map(|(code, rate)| (*code, rate.get()))))
}

#[cfg(test)]
mod tests {
    use laravel::time::civil::date;

    use super::*;
    use crate::Currency;

    #[test]
    fn reads_rates_as_the_digits_sent() {
        let table = parse(include_str!("../../tests/fixtures/oxr-latest.json"), None).unwrap();
        assert_eq!(table.date, date(2026, 12, 10));
        assert_eq!(table.base.code(), "USD");
        let eur = Currency::of("EUR").unwrap();
        assert_eq!(table.rates[&eur].to_string(), "0.921234");
        // BTC isn't a currency here, so it's left out.
        assert!(table.rates.keys().all(|currency| currency.is_iso()));
    }

    #[test]
    fn an_error_answer_says_why() {
        let error = parse(include_str!("../../tests/fixtures/oxr-error.json"), None).unwrap_err();
        assert!(error.to_string().contains("Invalid App ID"), "{error}");
    }
}
