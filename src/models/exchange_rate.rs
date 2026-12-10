use std::future::{Future, IntoFuture};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use laravel::cache;
use laravel::container::Inject;
use laravel::db::{self, Values, col};
use laravel::numeric::Decimal;
use laravel::time::civil::Date;
use laravel::time::{ToSpan, today};
use serde::{Deserialize, Serialize};

use crate::money::ratio::Ratio;
use crate::providers::{Providers, RateTable, failed, storable};
use crate::{
    Currency, CurrencyConfig, Error, ExactMoney, FakeProvider, IntoCurrency, Money, Rounding,
};

/// The table rates are stored in, one row per provider, date, base and quote.
pub(crate) const TABLE: &str = "currency_exchange_rates";

/// Significant digits kept for a rate the package works out (an inverse or a cross rate).
const DIGITS: i32 = 15;

/// Decimals the rates table keeps, rounded half-even.
pub(crate) const DECIMALS: u32 = 12;

type Pending<T> = Pin<Box<dyn Future<Output = laravel::Result<T>> + Send>>;

/// A rate and where it came from: one unit of `base` buys `value` of `quote`, as `provider`
/// published it for `date`. Conversions return the rate they used, so you can store it with
/// what you charged.
///
/// A rate the provider didn't publish itself (the inverse of one, or a cross rate through its
/// base currency) is worked out from the provider's rates on that date and kept to 15
/// significant digits; the conversion uses that `value`, so `amount × value`, rounded, is always
/// the result.
///
/// ```no_run
/// use laravel_currency::ExchangeRate;
///
/// # async fn example() -> laravel::Result<()> {
/// let rate = ExchangeRate::find("USD", "EUR").await?;
///
/// println!("1 USD = {} EUR ({}, {})", rate.value, rate.provider, rate.date);
/// # Ok(()) }
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ExchangeRate {
    /// The currency converted from.
    pub base: Currency,
    /// The currency converted to.
    pub quote: Currency,
    /// How much `quote` one unit of `base` buys.
    pub value: Decimal,
    /// The provider's name, such as `ecb`, or `none` between a currency and itself.
    pub provider: String,
    /// The date the provider published the rate for.
    pub date: Date,
}

impl ExchangeRate {
    /// The latest stored rate from `base` to `quote`; add `.on(date)` for the rate in force on a
    /// past date. Providers are tried in their configured order.
    ///
    /// ```no_run
    /// use laravel::time::civil::date;
    /// use laravel_currency::ExchangeRate;
    ///
    /// # async fn example() -> laravel::Result<()> {
    /// let today = ExchangeRate::find("USD", "EUR").await?;
    /// let then = ExchangeRate::find("USD", "EUR").on(date(2026, 12, 4)).await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::UnknownCurrency`], [`Error::NoRate`] when no provider has a rate within
    /// `CURRENCY_MAX_RATE_AGE` days before the date, and database errors.
    pub fn find(base: impl IntoCurrency, quote: impl IntoCurrency) -> FindRate {
        FindRate {
            base: base.into_currency(),
            quote: quote.into_currency(),
            date: None,
        }
    }

    /// Fetches the latest rates from every provider and stores them; add `.on(date)` for a past
    /// date, or `.provider(name)` for one provider. `currency:refresh` runs it, scheduled on one
    /// server; several at once are safe too, as each provider's rates for a date are one upsert,
    /// the same on every server.
    ///
    /// ```no_run
    /// use laravel_currency::ExchangeRate;
    ///
    /// # async fn example() -> laravel::Result<()> {
    /// for refreshed in ExchangeRate::refresh().await? {
    ///     println!("{}: {} rates for {}", refreshed.provider, refreshed.rates, refreshed.date);
    /// }
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// The first provider's failure, after the others' rates are stored; [`Error::Config`] for a
    /// `.provider(name)` the application doesn't have; database errors.
    pub fn refresh() -> Refresh {
        Refresh {
            date: None,
            provider: None,
        }
    }

    /// For tests: swaps the application's rate providers for one [`FakeProvider`] named `fake`,
    /// as `mail::fake()` swaps its mailer, and returns it. Give it rates, then
    /// [`store`](FakeProvider::store) them, or run `currency:refresh`, which then fetches from it
    /// alone. Call it before the requests that look rates up.
    ///
    /// ```no_run
    /// use laravel::testing::prelude::*;
    /// use laravel::time::today;
    /// use laravel_currency::ExchangeRate;
    ///
    /// # async fn example(app: Application) -> laravel::Result<()> {
    /// let rates = ExchangeRate::fake(&app).rates(today(), "EUR", [("USD", "1.0855")]);
    /// rates.store().await?;
    ///
    /// app.get("/?currency=EUR").await.assert_ok();
    /// rates.fail("503 Service Unavailable"); // and currency:refresh fails
    /// # Ok(()) }
    /// ```
    pub fn fake(app: &laravel::Application) -> FakeProvider {
        let fake = FakeProvider::new();
        app.swap(Providers(vec![Arc::new(fake.clone())]));
        fake
    }

    fn same(currency: Currency, date: Date) -> Self {
        Self {
            base: currency,
            quote: currency,
            value: Decimal::from(1),
            provider: "none".to_owned(),
            date,
        }
    }
}

/// A rate lookup, awaited for its [`ExchangeRate`]. Start one with [`ExchangeRate::find`].
#[must_use = "a lookup does nothing until it's awaited"]
pub struct FindRate {
    base: Result<Currency, Error>,
    quote: Result<Currency, Error>,
    date: Option<Date>,
}

impl FindRate {
    /// The rate in force on `date`: the provider's last one on or before it.
    ///
    /// ```no_run
    /// use laravel::time::civil::date;
    /// use laravel_currency::ExchangeRate;
    ///
    /// # async fn example() -> laravel::Result<()> {
    /// let rate = ExchangeRate::find("USD", "JPY").on(date(2026, 12, 6)).await?; // a Sunday: Friday's
    /// # Ok(()) }
    /// ```
    pub fn on(mut self, date: Date) -> Self {
        self.date = Some(date);
        self
    }
}

impl IntoFuture for FindRate {
    type Output = laravel::Result<ExchangeRate>;
    type IntoFuture = Pending<ExchangeRate>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move { find(self.base?, self.quote?, self.date).await })
    }
}

/// A converted amount and the rate that converted it.
///
/// ```no_run
/// use laravel_currency::{Money, Rounding};
///
/// # async fn example() -> laravel::Result<()> {
/// let conversion = Money::of("49.00", "USD")?.convert("EUR", Rounding::HalfEven).await?;
///
/// println!("{} at {} from {} on {}", conversion.money, conversion.rate.value,
///     conversion.rate.provider, conversion.rate.date);
/// # Ok(()) }
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Conversion {
    /// The amount in the new currency.
    pub money: Money,
    /// The rate it was converted at, with its provider and date.
    pub rate: ExchangeRate,
}

/// A conversion, awaited for its [`Conversion`]. Start one with [`Money::convert`].
#[must_use = "a conversion does nothing until it's awaited"]
pub struct Convert {
    money: Money,
    to: Result<Currency, Error>,
    rounding: Rounding,
    date: Option<Date>,
}

impl Convert {
    /// Converts at the rate in force on `date`, such as the day of an order.
    ///
    /// ```no_run
    /// use laravel::time::civil::date;
    /// use laravel_currency::{Money, Rounding};
    ///
    /// # async fn example() -> laravel::Result<()> {
    /// let then = Money::of(100, "USD")?.convert("GBP", Rounding::HalfUp).on(date(2026, 12, 1)).await?;
    /// # Ok(()) }
    /// ```
    pub fn on(mut self, date: Date) -> Self {
        self.date = Some(date);
        self
    }
}

impl IntoFuture for Convert {
    type Output = laravel::Result<Conversion>;
    type IntoFuture = Pending<Conversion>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            let (money, to) = (self.money, self.to?);
            let rate = find(money.currency, to, self.date).await?;
            let value = Ratio::decimal(&rate.value).expect("a rate is a decimal");
            let minor = money
                .ratio()
                .mul(&value)
                .scale(i32::from(to.decimals()) - i32::from(money.currency.decimals()));
            Ok(Conversion {
                money: ExactMoney::from_ratio(minor, to).round(self.rounding)?,
                rate,
            })
        })
    }
}

impl Money {
    /// Converts the amount at the latest stored rate, rounded as you say; add `.on(date)` for
    /// a past date's rate. The [`Conversion`] has the rate it used, its provider and its date.
    ///
    /// ```no_run
    /// use laravel_currency::{Money, Rounding};
    ///
    /// # async fn example() -> laravel::Result<()> {
    /// let eur = Money::of("49.00", "USD")?.convert("EUR", Rounding::HalfEven).await?.money;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// When awaited: [`Error::UnknownCurrency`], [`Error::NoRate`], [`Error::RoundingNecessary`],
    /// [`Error::Overflow`], and database errors.
    pub fn convert(self, currency: impl IntoCurrency, rounding: Rounding) -> Convert {
        Convert {
            money: self,
            to: currency.into_currency(),
            rounding,
            date: None,
        }
    }
}

/// A refresh, awaited for what it stored. Start one with [`ExchangeRate::refresh`].
#[must_use = "a refresh does nothing until it's awaited"]
pub struct Refresh {
    date: Option<Date>,
    provider: Option<String>,
}

/// What a refresh stored from one provider.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Refreshed {
    /// The provider's name.
    pub provider: String,
    /// The date its rates are for.
    pub date: Date,
    /// How many rates it stored.
    pub rates: usize,
}

impl Refresh {
    /// Fetches the rates in force on `date` instead of the latest.
    ///
    /// ```no_run
    /// use laravel::time::civil::date;
    /// use laravel_currency::ExchangeRate;
    ///
    /// # async fn example() -> laravel::Result<()> {
    /// ExchangeRate::refresh().on(date(2026, 11, 30)).await?;
    /// # Ok(()) }
    /// ```
    pub fn on(mut self, date: Date) -> Self {
        self.date = Some(date);
        self
    }

    /// Fetches from this provider only.
    ///
    /// ```no_run
    /// use laravel_currency::ExchangeRate;
    ///
    /// # async fn example() -> laravel::Result<()> {
    /// ExchangeRate::refresh().provider("ecb").await?;
    /// # Ok(()) }
    /// ```
    pub fn provider(mut self, name: &str) -> Self {
        self.provider = Some(name.to_owned());
        self
    }
}

impl IntoFuture for Refresh {
    type Output = laravel::Result<Vec<Refreshed>>;
    type IntoFuture = Pending<Vec<Refreshed>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            let providers = providers().await?;
            let chosen: Vec<_> = providers
                .0
                .iter()
                .filter(|provider| {
                    self.provider
                        .as_deref()
                        .is_none_or(|name| provider.name() == name)
                })
                .collect();
            if chosen.is_empty()
                && let Some(name) = &self.provider
            {
                return Err(Error::config(
                    "provider",
                    format!(
                        "There's no `{name}` rate provider in this application: use {}.",
                        providers.names()
                    ),
                )
                .into());
            }
            // A table dated after the date asked for, or after today (tomorrow, for a feed dated
            // in UTC), would rule the lookups of a day it can't know yet.
            let last = self.date.unwrap_or_else(|| today().saturating_add(1.day()));
            let (mut refreshed, mut failure) = (Vec::new(), None);
            for provider in chosen {
                let fetched = provider.fetch(self.date).await.and_then(|table| {
                    if table.date > last {
                        return Err(failed(
                            provider.name(),
                            format!("it answered with rates for {}, after {last}", table.date),
                        ));
                    }
                    Ok(table)
                });
                match fetched {
                    Ok(table) => {
                        let rates = store(provider.name(), &table).await?;
                        refreshed.push(Refreshed {
                            provider: provider.name().to_owned(),
                            date: table.date,
                            rates,
                        });
                    }
                    Err(error) => {
                        tracing::warn!(provider = provider.name(), "{error}");
                        failure.get_or_insert(error);
                    }
                }
            }
            match failure {
                Some(error) => Err(error),
                None => Ok(refreshed),
            }
        })
    }
}

async fn providers() -> laravel::Result<Inject<Providers>> {
    laravel::resolve::<Providers>().await.map_err(|_| {
        Error::config(
            "CurrencyServiceProvider",
            "Exchange rates need the package's service provider: register it in src/app.rs, with providers.add(laravel_currency::CurrencyServiceProvider::new()).",
        )
        .into()
    })
}

/// Stores a provider's table: one upsert keyed by provider, date, base and quote, in key order,
/// retried on a deadlock, so any number of servers may store the same table at once. Then
/// forgets the cached lookups it changed. Returns how many rates it stored: a rate the table
/// can't hold as it is (zero, say, which would convert any amount to nothing) is left out.
pub(crate) async fn store(provider: &str, table: &RateTable) -> laravel::Result<usize> {
    let now = laravel::now().timestamp();
    let rows: Vec<Values> = table
        .rates
        .iter()
        .filter_map(|(quote, rate)| {
            let text = Ratio::decimal(rate)
                .filter(|_| storable(rate))
                .map(|rate| rate.to_decimal_string(DECIMALS));
            if text.is_none() {
                tracing::warn!(provider, %quote, %rate, "left out a rate the rates table can't hold");
            }
            Some(
                Values::new()
                    .set("provider", provider)
                    .set("date", table.date)
                    .set("base", table.base)
                    .set("quote", *quote)
                    .set("rate", text?)
                    .set("created_at", now)
                    .set("updated_at", now),
            )
        })
        .collect();
    if rows.is_empty() {
        return Ok(0);
    }
    db::transaction_with_attempts(5, async |_| {
        db::table(TABLE)
            .upsert(
                rows.clone(),
                ["provider", "date", "base", "quote"],
                ["rate", "updated_at"],
            )
            .await
    })
    .await?;
    let max_age = laravel::config().section::<CurrencyConfig>().max_rate_age;
    for days in 0..=max_age {
        // A cache that's down only means the lookups ask the database.
        let _ = cache::forget(&cache_key(provider, table.date.saturating_add(days.days()))).await;
    }
    Ok(rows.len())
}

/// A provider's stored rates for the date a lookup on `date` uses.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Stored {
    date: Date,
    rates: Vec<(Currency, Currency, Decimal)>,
}

fn cache_key(provider: &str, date: Date) -> String {
    format!("laravel-currency:rates:{provider}:{date}")
}

async fn find(
    base: Currency,
    quote: Currency,
    date: Option<Date>,
) -> laravel::Result<ExchangeRate> {
    let date = date.unwrap_or_else(today);
    if base == quote {
        return Ok(ExchangeRate::same(base, date));
    }
    let config = laravel::config().section::<CurrencyConfig>().clone();
    let providers = providers().await?;
    for provider in &providers.0 {
        let Some(stored) = stored(provider.name(), date, &config).await? else {
            continue;
        };
        if let Some(value) = rate_between(&stored.rates, base, quote) {
            return Ok(ExchangeRate {
                base,
                quote,
                value,
                provider: provider.name().to_owned(),
                date: stored.date,
            });
        }
    }
    Err(Error::NoRate {
        base,
        quote,
        date,
        max_age: config.max_rate_age,
        providers: providers.names(),
    }
    .into())
}

/// The provider's last stored date on or before `date`, at most `max_rate_age` days before, and
/// its rates, from the cache when it has them. A miss isn't cached, so rates stored by another
/// server are seen at once.
async fn stored(
    provider: &str,
    date: Date,
    config: &CurrencyConfig,
) -> laravel::Result<Option<Stored>> {
    let key = cache_key(provider, date);
    if let Ok(Some(stored)) = cache::get::<Stored>(&key).await {
        return Ok(Some(stored));
    }
    let latest: Option<Date> = db::table(TABLE)
        .filter(col("provider").eq(provider))
        .filter(col("date").le(date))
        .filter(col("date").ge(date.saturating_sub(config.max_rate_age.days())))
        .max("date")
        .await?;
    let Some(latest) = latest else {
        return Ok(None);
    };
    let rates = db::table(TABLE)
        .filter(col("provider").eq(provider))
        .filter(col("date").eq(latest))
        .select(["base", "quote", "rate"])
        .get::<(Currency, Currency, String)>()
        .await?
        .into_iter()
        .filter_map(|(base, quote, rate)| {
            Some((
                base,
                quote,
                rate.trim().parse::<Decimal>().ok()?.normalized(),
            ))
        })
        .collect();
    let stored = Stored {
        date: latest,
        rates,
    };
    let _ = cache::put(&key, &stored, Duration::from_secs(config.cache_ttl)).await;
    Ok(Some(stored))
}

/// The rate from `base` to `quote` in one provider's rates for a date: published, the inverse of
/// a published one, or through a currency both are quoted against. Only a rate the rates table
/// holds counts, so a row written by hand or a cache entry can't make one of zero.
fn rate_between(
    rates: &[(Currency, Currency, Decimal)],
    base: Currency,
    quote: Currency,
) -> Option<Decimal> {
    let stored = |from: Currency, to: Currency| {
        rates
            .iter()
            .find(|(b, q, _)| *b == from && *q == to)
            .map(|(_, _, rate)| rate)
            .filter(|rate| storable(rate) && Ratio::decimal(rate).is_some())
    };
    if let Some(rate) = stored(base, quote) {
        return Some(rate.clone());
    }
    let published = |from, to| Ratio::decimal(stored(from, to)?);
    let worked_out = published(quote, base)
        .and_then(|inverse| Ratio::int(1).div(&inverse))
        .or_else(|| {
            rates
                .iter()
                .find_map(|(pivot, _, _)| published(*pivot, quote)?.div(&published(*pivot, base)?))
        })?;
    worked_out
        .significant(DIGITS)
        .to_exact_string()?
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rates(rows: &[(&str, &str, &str)]) -> Vec<(Currency, Currency, Decimal)> {
        rows.iter()
            .map(|(b, q, r)| {
                (
                    Currency::of(b).unwrap(),
                    Currency::of(q).unwrap(),
                    r.parse().unwrap(),
                )
            })
            .collect()
    }

    fn between(rows: &[(Currency, Currency, Decimal)], base: &str, quote: &str) -> Option<String> {
        rate_between(
            rows,
            Currency::of(base).unwrap(),
            Currency::of(quote).unwrap(),
        )
        .map(|rate| rate.to_string())
    }

    #[test]
    fn rates_are_published_inverted_or_crossed_through_the_base() {
        let ecb = rates(&[
            ("EUR", "USD", "1.0855"),
            ("EUR", "GBP", "0.83418"),
            ("EUR", "JPY", "174.98"),
        ]);
        assert_eq!(between(&ecb, "EUR", "USD").as_deref(), Some("1.0855"));
        assert_eq!(
            between(&ecb, "USD", "EUR").as_deref(),
            Some("0.921234454168586")
        );
        assert_eq!(
            between(&ecb, "USD", "GBP").as_deref(),
            Some("0.768475356978351")
        );
        assert_eq!(
            between(&ecb, "GBP", "JPY").as_deref(),
            Some("209.762880912992")
        );
        assert_eq!(between(&ecb, "USD", "CHF"), None);
    }
}
