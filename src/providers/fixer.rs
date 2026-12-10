use std::collections::BTreeMap;
use std::fmt;

use laravel::http::client;
use laravel::time::civil::Date;
use serde::Deserialize;
use serde_json::value::RawValue;

use super::{RateProvider, RateTable, failed, parse_date};

/// Fixer (fixer.io): about 170 currencies against EUR, with an access key (`FIXER_ACCESS_KEY`).
/// Its free plan answers on `http://` only, which sends the key in the clear and lets anyone on
/// the way change the rates: `FIXER_URL=http://data.fixer.io/api` stops the application starting
/// unless `FIXER_ALLOW_HTTP=true` accepts that. Stored as `fixer`.
///
/// ```
/// use laravel_currency::{Fixer, RateProvider};
///
/// assert_eq!(Fixer::new("key").name(), "fixer");
/// ```
#[derive(Clone)]
pub struct Fixer {
    access_key: String,
    url: String,
}

impl fmt::Debug for Fixer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Fixer")
            .field("access_key", &"[redacted]")
            .field("url", &self.url)
            .finish()
    }
}

impl Fixer {
    /// The provider with your access key, on `https://data.fixer.io/api`.
    ///
    /// ```
    /// let fixer = laravel_currency::Fixer::new("your-access-key");
    /// ```
    #[must_use]
    pub fn new(access_key: impl Into<String>) -> Self {
        Self {
            access_key: access_key.into(),
            url: "https://data.fixer.io/api".to_owned(),
        }
    }

    /// The provider on another API address, such as a proxy's. Over `http://`, as the free plan
    /// answers, the key travels in the clear and the rates can be changed on the way.
    ///
    /// ```
    /// let fixer = laravel_currency::Fixer::new("key").url("https://fixer.internal.example/api");
    /// ```
    #[must_use]
    pub fn url(mut self, url: &str) -> Self {
        url.trim_end_matches('/').clone_into(&mut self.url);
        self
    }
}

#[derive(Deserialize)]
struct Answer<'a> {
    date: Option<&'a str>,
    base: Option<&'a str>,
    #[serde(borrow)]
    rates: Option<BTreeMap<&'a str, &'a RawValue>>,
    error: Option<Refusal<'a>>,
}

#[derive(Deserialize)]
struct Refusal<'a> {
    #[serde(rename = "type")]
    kind: Option<&'a str>,
    info: Option<&'a str>,
}

#[async_trait::async_trait]
impl RateProvider for Fixer {
    fn name(&self) -> &str {
        "fixer"
    }

    async fn fetch(&self, date: Option<Date>) -> laravel::Result<RateTable> {
        let path = date.map_or_else(|| "latest".to_owned(), |date| date.to_string());
        let response = client::get(format!("{}/{path}", self.url))
            .query([("access_key", self.access_key.as_str())])
            .await?;
        parse(&response.text())
    }
}

pub(crate) fn parse(body: &str) -> laravel::Result<RateTable> {
    let name = "fixer";
    let answer: Answer<'_> = serde_json::from_str(body)
        .map_err(|error| failed(name, format!("its answer couldn't be read: {error}")))?;
    let (Some(date), Some(base), Some(rates)) = (answer.date, answer.base, answer.rates) else {
        let refusal = answer.error.as_ref();
        return Err(failed(
            name,
            refusal
                .and_then(|refusal| refusal.info.or(refusal.kind))
                .unwrap_or("it answered without rates"),
        ));
    };
    Ok(RateTable::new(parse_date(name, date)?, base)?
        .known(rates.iter().map(|(code, rate)| (*code, rate.get()))))
}

#[cfg(test)]
mod tests {
    use laravel::time::civil::date;

    use super::*;
    use crate::Currency;

    #[test]
    fn reads_a_historical_answer() {
        let table = parse(include_str!("../../tests/fixtures/fixer-historical.json")).unwrap();
        assert_eq!(table.date, date(2026, 12, 4));
        assert_eq!(table.base.code(), "EUR");
        let gbp = Currency::of("GBP").unwrap();
        assert_eq!(table.rates[&gbp].to_string(), "0.834201");
    }

    #[test]
    fn a_refusal_says_why() {
        let error = parse(include_str!("../../tests/fixtures/fixer-error.json")).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("You have not supplied an API Access Key"),
            "{error}"
        );
    }
}
