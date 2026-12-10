use laravel::http::client;
use laravel::time::civil::Date;
use laravel::time::{ToSpan, today};

use super::{RateProvider, RateTable, failed, parse_date};

const DAILY: &str = "https://www.ecb.europa.eu/stats/eurofxref/eurofxref-daily.xml";
const LAST_90_DAYS: &str = "https://www.ecb.europa.eu/stats/eurofxref/eurofxref-hist-90d.xml";
const SINCE_1999: &str = "https://www.ecb.europa.eu/stats/eurofxref/eurofxref-hist.xml";

/// The European Central Bank's euro reference rates: free, no key, about 30 currencies, published
/// around 16:00 CET on working days. Stored as `ecb`.
///
/// ```
/// use laravel_currency::{Ecb, RateProvider};
///
/// assert_eq!(Ecb::new().name(), "ecb");
/// ```
#[derive(Clone, Debug, Default)]
pub struct Ecb;

impl Ecb {
    /// The provider.
    ///
    /// ```
    /// let ecb = laravel_currency::Ecb::new();
    /// ```
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

#[async_trait::async_trait]
impl RateProvider for Ecb {
    fn name(&self) -> &str {
        "ecb"
    }

    async fn fetch(&self, date: Option<Date>) -> laravel::Result<RateTable> {
        // The 90-day file is small; anything older is in the whole history (about 6 MB).
        let url = match date {
            None => DAILY,
            Some(date) if date >= today() - 85.days() => LAST_90_DAYS,
            Some(_) => SINCE_1999,
        };
        let response = client::get(url).await?;
        if !response.successful() {
            return Err(failed(
                "ecb",
                format!("{url} answered {}", response.status()),
            ));
        }
        parse(&response.text(), date)
    }
}

/// The table in force on `date` (the latest one when `None`): the last `<Cube time>` on or before
/// it.
pub(crate) fn parse(xml: &str, date: Option<Date>) -> laravel::Result<RateTable> {
    let mut best: Option<RateTable> = None;
    let mut current: Option<(Date, Vec<(&str, &str)>)> = None;
    let mut keep = |day: Option<(Date, Vec<(&str, &str)>)>| -> laravel::Result<()> {
        if let Some((day, rates)) = day {
            let wanted = date.is_none_or(|date| day <= date);
            if wanted && best.as_ref().is_none_or(|best| day > best.date) {
                best = Some(RateTable::new(day, "EUR")?.known(rates));
            }
        }
        Ok(())
    };
    for tag in xml.split('<').filter(|tag| tag.starts_with("Cube")) {
        if let Some(time) = attribute(tag, "time") {
            keep(current.take())?;
            current = Some((parse_date("ecb", time)?, Vec::new()));
        } else if let (Some(code), Some(rate), Some((_, rates))) = (
            attribute(tag, "currency"),
            attribute(tag, "rate"),
            current.as_mut(),
        ) {
            rates.push((code, rate));
        }
    }
    keep(current)?;
    best.filter(|table| !table.rates.is_empty()).ok_or_else(|| {
        failed(
            "ecb",
            match date {
                Some(date) => format!("there are no reference rates on or before {date}"),
                None => "the reference rates couldn't be read".to_owned(),
            },
        )
    })
}

/// The value of `name='...'` or `name="..."` in a tag.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let start = tag.find(&format!(" {name}="))? + name.len() + 2;
    let quote = tag[start..]
        .chars()
        .next()
        .filter(|quote| matches!(quote, '\'' | '"'))?;
    let rest = &tag[start + 1..];
    Some(&rest[..rest.find(quote)?])
}

#[cfg(test)]
mod tests {
    use laravel::time::civil::date;

    use super::*;

    const DAILY: &str = include_str!("../../tests/fixtures/ecb-daily.xml");
    const HISTORY: &str = include_str!("../../tests/fixtures/ecb-hist-90d.xml");

    #[test]
    fn reads_the_daily_file() {
        let table = parse(DAILY, None).unwrap();
        assert_eq!(table.date, date(2026, 12, 10));
        assert_eq!(table.base.code(), "EUR");
        assert_eq!(table.rates.len(), 29);
        let usd = crate::Currency::of("USD").unwrap();
        assert_eq!(table.rates[&usd].to_string(), "1.0855");
    }

    #[test]
    fn a_past_date_gets_the_last_table_on_or_before_it() {
        let saturday = parse(HISTORY, Some(date(2026, 12, 5))).unwrap();
        assert_eq!(saturday.date, date(2026, 12, 4));
        let friday = parse(HISTORY, Some(date(2026, 12, 4))).unwrap();
        assert_eq!(friday, saturday);
        assert!(parse(HISTORY, Some(date(1990, 1, 1))).is_err());
        assert!(parse("<html>maintenance</html>", None).is_err());
    }

    #[test]
    fn an_attribute_quoted_with_anything_but_quotes_is_refused() {
        for xml in [
            "<Cube time=\u{e9}2026-12-10\u{e9}><Cube currency='USD' rate='1.0855'/></Cube>",
            "<Cube time='2026-12-10'><Cube currency='USD' rate=\u{e9}1.0855\u{e9}/></Cube>",
        ] {
            assert!(parse(xml, None).is_err(), "{xml}");
        }
    }
}
