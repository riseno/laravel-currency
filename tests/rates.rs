//! Exchange rates: refreshing them on every server at once, looking them up, converting with
//! provenance, and the real providers' answers, recorded, through the HTTP client's fake.

mod common;

use std::sync::{Arc, Mutex};

use common::{TODAY, cluster, cluster_of, cluster_serving, cluster_with, ecb_rates, money};
use laravel::db::{self, col, values};
use laravel::http::client;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::civil::{Date, date};
use laravel::time::{Timestamp, ToSpan};
use laravel_currency::{
    Currency, Error, ExchangeRate, FakeProvider, RateProvider, RateTable, Rounding,
};

const TABLE: &str = "currency_exchange_rates";

async fn stored_rates() -> Vec<(String, String, String, Decimal)> {
    db::table(TABLE)
        .order_by("provider")
        .order_by("date")
        .order_by("quote")
        .select(["provider", "base", "quote", "rate"])
        .get::<(String, String, String, String)>()
        .await
        .unwrap()
        .into_iter()
        .map(|(provider, base, quote, rate)| (provider, base, quote, rate.parse().unwrap()))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refresh_stores_the_providers_rates_and_conversions_record_which_they_used() {
    let cluster = cluster(1).await;
    ecb_rates(&cluster.rates);
    cluster
        .app()
        .command("currency:refresh")
        .await
        .assert_successful()
        .assert_error_output_contains("fake: stored 5 rates for 2026-12-10.");

    cluster
        .on(0, async || {
            assert_eq!(stored_rates().await.len(), 5);

            // Published, inverted and crossed through the provider's base.
            let published = ExchangeRate::find("EUR", "USD").await.unwrap();
            assert_eq!(
                (
                    published.value.to_string(),
                    published.provider.as_str(),
                    published.date
                ),
                ("1.0855".to_owned(), "fake", TODAY)
            );
            let inverse = ExchangeRate::find("USD", "EUR").await.unwrap();
            assert_eq!(inverse.value.to_string(), "0.921234454168586");
            let cross = ExchangeRate::find("usd", "gbp").await.unwrap();
            assert_eq!(cross.value.to_string(), "0.768475356978351");

            // 49.00 USD at that cross rate is 37.655292 GBP, rounded as told.
            let price = money("49.00", "USD");
            let half_even = price.convert("GBP", Rounding::HalfEven).await.unwrap();
            assert_eq!(half_even.money, money("37.66", "GBP"));
            assert_eq!(half_even.rate, cross);
            let down = price.convert("GBP", Rounding::Down).await.unwrap();
            assert_eq!(down.money, money("37.65", "GBP"));

            // Between currencies of other decimals: USD cents to whole yen and whole krónur.
            let yen = price.convert("JPY", Rounding::HalfUp).await.unwrap();
            assert_eq!(yen.money, money("7899", "JPY"));
            let kronur = money("1.00", "EUR")
                .convert("ISK", Rounding::HalfUp)
                .await
                .unwrap();
            assert_eq!(kronur.money, money("137", "ISK"));

            // A currency and itself needs no rate.
            let same = price.convert("USD", Rounding::Unnecessary).await.unwrap();
            assert_eq!((same.money, same.rate.provider.as_str()), (price, "none"));
        })
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_missing_rate_is_an_error_that_says_what_to_run() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let error = money("1", "USD")
                .convert("EUR", Rounding::HalfUp)
                .await
                .unwrap_err();
            assert!(matches!(
                Error::from_laravel(&error),
                Some(Error::NoRate { .. })
            ));
            assert!(
                error.to_string().contains("run `currency:refresh`"),
                "{error}"
            );
            assert_eq!(error.status(), 503);
        })
        .await;
    // A provider that doesn't quote the pair isn't a rate either.
    ecb_rates(&cluster.rates);
    cluster
        .app()
        .command("currency:refresh")
        .await
        .assert_successful();
    cluster
        .on(0, async || {
            let error = ExchangeRate::find("USD", "KWD").await.unwrap_err();
            assert!(matches!(
                Error::from_laravel(&error),
                Some(Error::NoRate { .. })
            ));
        })
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn historical_rates_are_the_last_on_or_before_the_date_within_the_max_age() {
    let cluster = cluster(1).await;
    let rates = ecb_rates(&cluster.rates)
        .rates(date(2026, 12, 4), "EUR", [("USD", "1.0801")])
        .rates(date(2026, 11, 20), "EUR", [("USD", "1.0602")]);
    for day in ["2026-12-04", "2026-11-20"] {
        cluster
            .app()
            .command(&format!("currency:refresh --date={day}"))
            .await
            .assert_successful();
    }
    cluster
        .app()
        .command("currency:refresh")
        .await
        .assert_successful();
    assert_eq!(rates.fetches(), 3);

    cluster
        .on(0, async || {
            let on = async |day| {
                ExchangeRate::find("EUR", "USD")
                    .on(day)
                    .await
                    .map(|rate| (rate.value.to_string(), rate.date))
            };
            // The weekend has Friday's rate; a day before any is no rate.
            assert_eq!(
                on(date(2026, 12, 6)).await.unwrap(),
                ("1.0801".into(), date(2026, 12, 4))
            );
            assert_eq!(
                on(date(2026, 12, 4)).await.unwrap(),
                ("1.0801".into(), date(2026, 12, 4))
            );
            assert_eq!(
                on(date(2026, 11, 27)).await.unwrap(),
                ("1.0602".into(), date(2026, 11, 20))
            );
            // Eight days on, the 20th is older than CURRENCY_MAX_RATE_AGE's 7.
            assert!(on(date(2026, 11, 28)).await.is_err());
            assert!(on(date(2026, 11, 19)).await.is_err());
            assert_eq!(on(TODAY).await.unwrap(), ("1.0855".into(), TODAY));

            let then = money("100", "EUR")
                .convert("USD", Rounding::HalfUp)
                .on(date(2026, 12, 5))
                .await
                .unwrap();
            assert_eq!(
                (then.money, then.rate.date),
                (money("108.01", "USD"), date(2026, 12, 4))
            );
        })
        .await;
}

/// Every server runs the scheduled refresh at once: the scheduler's one-server rule isn't used,
/// so the upserts meet, and each rate is still one row with the provider's value.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refresh_running_on_every_server_at_once_stores_each_rate_once() {
    let cluster = cluster(4).await;
    // About as many rates as Open Exchange Rates publishes in a day.
    let quotes: Vec<&str> = "AED AFN ALL AMD AOA ARS AUD AWG AZN BAM BBD BDT BHD BIF BMD BND \
        BOB BRL BSD BTN BWP BYN BZD CAD CDF CHF CLP CNY COP CRC CUP CVE CZK DJF DKK DOP DZD EGP ERN \
        ETB FJD FKP GBP GEL GHS GIP GMD GNF GTQ GYD HKD HNL HTG HUF IDR ILS INR IQD IRR ISK JMD JOD \
        JPY KES KGS KHR KMF KPW KRW KWD KYD KZT LAK LBP LKR LRD LSL LYD MAD MDL MGA MKD MMK MNT MOP \
        MRU MUR MVR MWK MXN MYR MZN NAD NGN NIO NOK NPR NZD OMR PAB PEN PGK PHP PKR PLN PYG QAR RON \
        RSD RUB RWF SAR SBD SCR SDG SEK SGD SHP SLE SOS SRD SSP STN SVC SYP SZL THB TJS TMT TND TOP \
        TRY TTD TWD TZS UAH UGX USD UYU UZS VES VND VUV WST XAF XCD XOF XPF YER ZAR ZMW"
        .split_whitespace()
        .collect();
    for round in 1..=5_u32 {
        let rates: Vec<(&str, String)> = quotes
            .iter()
            .enumerate()
            .map(|(i, code)| (*code, format!("{}.{round}7", i + 1)))
            .collect();
        let _ = cluster.rates.clone().rates(
            TODAY,
            "EUR",
            rates.iter().map(|(code, rate)| (*code, rate.as_str())),
        );
        let runs: Vec<_> = (0..12)
            .map(|i| {
                let app = cluster.apps[i % cluster.apps.len()].clone();
                tokio::spawn(async move {
                    app.command("currency:refresh").await.assert_successful();
                })
            })
            .collect();
        for run in runs {
            run.await.expect("a refresh panicked");
        }
        let mut expected: Vec<(String, String)> = rates
            .iter()
            .map(|(code, rate)| ((*code).to_owned(), rate.clone()))
            .collect();
        expected.sort();
        for i in 0..cluster.apps.len() {
            cluster
                .on(i, async || {
                    let stored: Vec<(String, String)> = stored_rates()
                        .await
                        .into_iter()
                        .map(|(_, _, quote, rate)| (quote, rate.normalized().to_string()))
                        .collect();
                    assert_eq!(stored, expected, "round {round}");
                })
                .await;
        }
    }
    assert_eq!(cluster.rates.fetches(), 60);
}

/// Servers whose fetches got different revisions of one day's rates, refreshing at once, end
/// with one row per rate holding one of the revisions; and a server that looked for the rate
/// before it was stored sees it as soon as it is, as a miss isn't cached.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn servers_storing_different_revisions_at_once_end_with_one_row_per_rate() {
    let revisions = ["1.0855", "1.0856", "1.0857"];
    let providers: Vec<FakeProvider> = revisions
        .iter()
        .map(|usd| FakeProvider::new().rates(TODAY, "EUR", [("USD", *usd), ("GBP", "0.83418")]))
        .collect();
    let cluster = cluster_of(&providers).await;
    cluster
        .on(2, async || {
            assert!(ExchangeRate::find("EUR", "USD").await.is_err())
        })
        .await;
    for _ in 0..5 {
        let runs: Vec<_> = cluster
            .apps
            .iter()
            .cloned()
            .map(|app| {
                tokio::spawn(async move {
                    app.command("currency:refresh").await.assert_successful();
                })
            })
            .collect();
        for run in runs {
            run.await.expect("a refresh panicked");
        }
        cluster
            .on(0, async || {
                let stored = stored_rates().await;
                assert_eq!(stored.len(), 2);
                let usd = stored[1].3.normalized().to_string();
                assert!(revisions.contains(&usd.as_str()), "{usd}");
            })
            .await;
    }
    cluster
        .on(2, async || {
            let rate = ExchangeRate::find("EUR", "USD").await.unwrap();
            assert!(revisions.contains(&rate.value.to_string().as_str()));
        })
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_provider_that_fails_leaves_the_stored_rates_and_fails_the_command() {
    let cluster = cluster(1).await;
    ecb_rates(&cluster.rates);
    cluster
        .app()
        .command("currency:refresh")
        .await
        .assert_successful();
    cluster.rates.fail("503 Service Unavailable");
    cluster
        .app()
        .command("currency:refresh")
        .await
        .assert_failed()
        .assert_error_output_contains("503 Service Unavailable");
    cluster
        .on(0, async || {
            assert_eq!(
                ExchangeRate::find("EUR", "USD")
                    .await
                    .unwrap()
                    .value
                    .to_string(),
                "1.0855"
            )
        })
        .await;
    cluster
        .app()
        .command("currency:refresh --provider=nope")
        .await
        .assert_failed()
        .assert_error_output_contains("There's no `nope` rate provider");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_ecbs_recorded_files_are_fetched_and_stored() {
    let cluster = cluster(1).await;
    let app = cluster.with_envs(&[("CURRENCY_PROVIDERS", "ecb")]);
    app.scope(async || {
        let http = client::fake()
            .with(
                "www.ecb.europa.eu/stats/eurofxref/eurofxref-daily.xml",
                include_str!("fixtures/ecb-daily.xml"),
            )
            .with(
                "www.ecb.europa.eu/stats/eurofxref/eurofxref-hist-90d.xml",
                include_str!("fixtures/ecb-hist-90d.xml"),
            )
            .prevent_stray_requests();
        let latest = ExchangeRate::refresh().await.unwrap();
        assert_eq!(
            (latest[0].provider.as_str(), latest[0].date, latest[0].rates),
            ("ecb", TODAY, 29)
        );
        let past = ExchangeRate::refresh().on(date(2026, 12, 6)).await.unwrap();
        assert_eq!(past[0].date, date(2026, 12, 4));
        http.assert_sent_count(2);

        let pounds = money("100.00", "USD")
            .convert("GBP", Rounding::HalfEven)
            .await
            .unwrap();
        assert_eq!(
            (pounds.money, pounds.rate.provider.as_str()),
            (money("76.85", "GBP"), "ecb")
        );
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn open_exchange_rates_and_fixer_answers_are_read_and_their_refusals_reported() {
    let cluster = cluster(1).await;
    let app = cluster.with_envs(&[
        ("CURRENCY_PROVIDERS", "open_exchange_rates,fixer"),
        ("OPEN_EXCHANGE_RATES_APP_ID", "app-id"),
        ("FIXER_ACCESS_KEY", "fixer-key"),
    ]);
    app.scope(async || {
        let http = client::fake()
            .with(
                "openexchangerates.org/api/latest.json*",
                include_str!("fixtures/oxr-latest.json"),
            )
            .with(
                "data.fixer.io/api/latest*",
                include_str!("fixtures/fixer-error.json"),
            )
            .with(
                "data.fixer.io/api/2026-12-04*",
                include_str!("fixtures/fixer-historical.json"),
            )
            .prevent_stray_requests();
        // Fixer refuses the latest rates; Open Exchange Rates' are stored all the same.
        let error = ExchangeRate::refresh().await.unwrap_err();
        assert!(error.to_string().contains("fixer"), "{error}");
        assert!(
            error
                .to_string()
                .contains("You have not supplied an API Access Key"),
            "{error}"
        );
        http.assert_sent(|request| request.url().contains("app_id=app-id"));
        http.assert_sent(|request| request.url().contains("access_key=fixer-key"));
        let yen = ExchangeRate::find("USD", "JPY").await.unwrap();
        assert_eq!(
            (yen.value.to_string(), yen.provider.as_str()),
            ("161.195".into(), "open_exchange_rates")
        );

        ExchangeRate::refresh()
            .provider("fixer")
            .on(date(2026, 12, 4))
            .await
            .unwrap();
        // On the 4th only Fixer has a rate: lookups fall through to the next provider.
        let then = ExchangeRate::find("EUR", "GBP")
            .on(date(2026, 12, 4))
            .await
            .unwrap();
        assert_eq!(
            (then.value.to_string(), then.provider.as_str()),
            ("0.834201".into(), "fixer")
        );
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_provider_that_cant_be_reached_never_shows_its_key() {
    let cluster = cluster(1).await;
    let app = cluster.with_envs(&[
        ("CURRENCY_PROVIDERS", "open_exchange_rates,fixer"),
        ("OPEN_EXCHANGE_RATES_APP_ID", "oxr-secret"),
        ("FIXER_ACCESS_KEY", "fixer-secret"),
    ]);
    app.scope(async || {
        let _http = client::fake()
            .with("openexchangerates.org/*", client::failed_connection())
            .with("data.fixer.io/*", client::failed_connection())
            .prevent_stray_requests();
        let error = format!("{:?}", ExchangeRate::refresh().await.unwrap_err());
        assert!(error.contains("openexchangerates.org"), "{error}");
        assert!(!error.contains("secret"), "{error}");
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_provider_named_without_its_key_stops_the_application_from_starting() {
    let cluster = cluster(1).await;
    let app = cluster.with_envs(&[("CURRENCY_PROVIDERS", "ecb,open_exchange_rates")]);
    let error = app
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();
    assert!(error.contains("OPEN_EXCHANGE_RATES_APP_ID"), "{error}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cached_tables_only_speed_lookups_up() {
    let cluster = cluster(2).await;
    ecb_rates(&cluster.rates);
    cluster
        .app()
        .command("currency:refresh")
        .await
        .assert_successful();
    cluster
        .on(1, async || {
            assert_eq!(
                ExchangeRate::find("EUR", "USD")
                    .await
                    .unwrap()
                    .value
                    .to_string(),
                "1.0855"
            )
        })
        .await;
    // A revision stored by server 0 forgets server 0's cache at once; server 1's memory cache
    // keeps the table it read until CURRENCY_CACHE_TTL, an hour, has passed.
    let _ = cluster
        .rates
        .clone()
        .rates(TODAY, "EUR", [("USD", "1.0999")]);
    cluster
        .app()
        .command("currency:refresh")
        .await
        .assert_successful();
    cluster
        .on(0, async || {
            assert_eq!(
                ExchangeRate::find("EUR", "USD")
                    .await
                    .unwrap()
                    .value
                    .to_string(),
                "1.0999"
            )
        })
        .await;
    cluster
        .on(1, async || {
            assert_eq!(
                ExchangeRate::find("EUR", "USD")
                    .await
                    .unwrap()
                    .value
                    .to_string(),
                "1.0855"
            )
        })
        .await;
    cluster.apps[1].travel(61.minutes());
    cluster
        .on(1, async || {
            let rate = ExchangeRate::find("EUR", "USD").on(TODAY).await.unwrap();
            assert_eq!(rate.value.to_string(), "1.0999");
            let row: Option<String> = db::table(TABLE)
                .filter(col("quote").eq("USD"))
                .value("rate")
                .await
                .unwrap();
            assert_eq!(row.unwrap(), "1.099900000000");
        })
        .await;
}

/// A provider that answers the table the test gives it, as a broken or hostile feed might.
#[derive(Clone, Default)]
struct Feed(Arc<Mutex<Option<RateTable>>>);

impl Feed {
    fn answer(&self, table: RateTable) {
        *self.0.lock().unwrap() = Some(table);
    }
}

#[laravel_currency::async_trait]
impl RateProvider for Feed {
    fn name(&self) -> &str {
        "feed"
    }

    async fn fetch(&self, _: Option<Date>) -> laravel::Result<RateTable> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .clone()
            .expect("the test gave an answer"))
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rates_that_would_convert_money_to_nothing_are_never_stored_or_used() {
    let feed = Feed::default();
    let cluster = cluster_serving(feed.clone()).await;
    let mut table = RateTable::new(TODAY, "EUR")
        .unwrap()
        .rate("USD", "1.0855")
        .unwrap();
    // What `rate()` would refuse, put in the table as a provider of its own can: zero, below
    // zero, and so small that PostgreSQL's and MySQL's 12 decimals store it as zero.
    for (quote, rate) in [("JPY", "0"), ("GBP", "-0.83"), ("CHF", "0.0000000000001")] {
        table
            .rates
            .insert(Currency::of(quote).unwrap(), rate.parse().unwrap());
    }
    feed.answer(table);
    cluster
        .app()
        .command("currency:refresh")
        .await
        .assert_successful();
    cluster
        .on(0, async || {
            // And one stored by hand, as a migration or an admin might.
            let now = laravel::now().timestamp();
            db::table(TABLE)
                .insert(values! {
                    provider: "feed", date: TODAY, base: "EUR", quote: "ISK", rate: "0",
                    created_at: now, updated_at: now,
                })
                .await
                .unwrap();
            for (base, quote) in [
                ("EUR", "JPY"),
                ("EUR", "GBP"),
                ("EUR", "CHF"),
                ("EUR", "ISK"),
                ("USD", "JPY"),
                ("JPY", "EUR"),
            ] {
                let converted = money("100", base).convert(quote, Rounding::Up).await;
                assert!(
                    converted.as_ref().is_err_and(|error| matches!(
                        Error::from_laravel(error),
                        Some(Error::NoRate { .. })
                    )),
                    "{base} to {quote}: {converted:?}"
                );
            }
            assert_eq!(
                money("100", "EUR")
                    .convert("USD", Rounding::Up)
                    .await
                    .unwrap()
                    .money,
                money("108.55", "USD")
            );
            assert_eq!(stored_rates().await.len(), 2);
        })
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tables_dated_after_today_or_the_date_asked_for_are_refused() {
    let feed = Feed::default();
    let cluster = cluster_serving(feed.clone()).await;
    let usd = |day| {
        RateTable::new(day, "EUR")
            .unwrap()
            .rate("USD", "1.0855")
            .unwrap()
    };
    for (asked, answered) in [
        (None, date(9999, 12, 31)),
        (None, date(2026, 12, 12)),
        (Some(date(2026, 12, 4)), date(2026, 12, 5)),
    ] {
        feed.answer(usd(answered));
        cluster
            .on(0, async || {
                let refresh = ExchangeRate::refresh();
                let refresh = match asked {
                    Some(day) => refresh.on(day),
                    None => refresh,
                };
                let error = refresh.await.unwrap_err();
                assert!(
                    matches!(Error::from_laravel(&error), Some(Error::Provider { .. })),
                    "{answered}: {error}"
                );
            })
            .await;
    }
    cluster
        .on(0, async || {
            assert!(stored_rates().await.is_empty());
            // A date at either end of the calendar finds no rate rather than panicking.
            for day in [Date::MIN, Date::MAX] {
                assert!(ExchangeRate::find("EUR", "USD").on(day).await.is_err());
            }
        })
        .await;
    // Tomorrow is today somewhere: a feed dated in UTC may be ahead of the application's day.
    feed.answer(usd(date(2026, 12, 11)));
    cluster
        .app()
        .command("currency:refresh")
        .await
        .assert_successful();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn settings_that_break_lookups_or_send_the_fixer_key_in_the_clear_stop_the_application() {
    let cluster = cluster(1).await;
    let fixer = [
        ("CURRENCY_PROVIDERS", "fixer"),
        ("FIXER_ACCESS_KEY", "fixer-key"),
    ];
    let over_http = [
        fixer[0],
        fixer[1],
        ("FIXER_URL", "http://data.fixer.io/api"),
    ];
    for (envs, says) in [
        (
            &[("CURRENCY_MAX_RATE_AGE", "-1")][..],
            "CURRENCY_MAX_RATE_AGE",
        ),
        (
            &[("CURRENCY_MAX_RATE_AGE", "10000000")][..],
            "CURRENCY_MAX_RATE_AGE",
        ),
        (&over_http[..], "FIXER_ALLOW_HTTP"),
    ] {
        let error = cluster
            .with_envs(envs)
            .boot()
            .await
            .expect_err("booting should fail")
            .to_string();
        assert!(error.contains(says), "{envs:?}: {error}");
    }
    let allowed = [
        over_http[0],
        over_http[1],
        over_http[2],
        ("FIXER_ALLOW_HTTP", "true"),
    ];
    cluster.with_envs(&allowed).boot().await.unwrap();
    cluster.with_envs(&fixer).boot().await.unwrap();
}

/// Rates are stored as the provider sent them, to 12 decimals, on every database: SQLite's
/// `decimal` is a float, which kept 15 significant digits.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rates_keep_every_digit_on_every_database() {
    let cluster = cluster(1).await;
    let _ = cluster.rates.clone().rates(
        TODAY,
        "EUR",
        [
            ("IDR", "17312.453456789012"),
            ("VND", "123456789012.123456789012"),
        ],
    );
    cluster
        .app()
        .command("currency:refresh")
        .await
        .assert_successful();
    cluster
        .on(0, async || {
            let value = |quote| async move {
                ExchangeRate::find("EUR", quote)
                    .await
                    .unwrap()
                    .value
                    .to_string()
            };
            assert_eq!(value("IDR").await, "17312.453456789012");
            assert_eq!(value("VND").await, "123456789012.123456789012");
            let dong = money("1000000.00", "EUR")
                .convert("VND", Rounding::HalfEven)
                .await
                .unwrap();
            assert_eq!(dong.money, money("123456789012123457", "VND"));
        })
        .await;
}

/// A lookup that finds nothing names the providers it asked and the age it allowed, which are
/// what to change.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_missing_rate_names_the_providers_asked_and_the_age_allowed() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let error = ExchangeRate::find("EUR", "USD")
                .await
                .unwrap_err()
                .to_string();
            assert!(error.contains("from fake"), "{error}");
            assert!(error.contains("7 days before"), "{error}");
            assert!(!error.contains("CURRENCY_PROVIDERS"), "{error}");
        })
        .await;
    let app = cluster.with_envs(&[("CURRENCY_MAX_RATE_AGE", "0")]);
    app.scope(async || {
        let error = ExchangeRate::find("EUR", "USD")
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("from ecb"), "{error}");
        assert!(
            error.contains("CURRENCY_MAX_RATE_AGE=0 allows no older rate"),
            "{error}"
        );
        assert!(!error.contains("0 days"), "{error}");
    })
    .await;
    // A provider the application doesn't have is told apart from those it has.
    cluster
        .app()
        .command("currency:refresh --provider=nope")
        .await
        .assert_failed()
        .assert_error_output_contains("use fake");
}

/// Settings with a typo stop the application and say which setting to fix, rather than run on
/// something else: a default of XYZ would have shown the whole shop in dollars.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn settings_with_a_typo_stop_the_application_and_name_the_setting() {
    let cluster = cluster(1).await;
    for (name, value) in [
        ("CURRENCY_MAX_RATE_AGE", "3651"),
        ("CURRENCY_DEFAULT", "XYZ"),
        ("CURRENCY_SUPPORTED", "USD, XYZ"),
        ("CURRENCY_LOCALE", "not a locale"),
        ("CURRENCY_REFRESH", "hourlyy"),
    ] {
        let error = cluster
            .with_envs(&[(name, value)])
            .boot()
            .await
            .expect_err("booting should fail");
        assert!(
            matches!(Error::from_laravel(&error), Some(Error::Config { setting, .. }) if setting == name),
            "{name}={value}: {error:?}"
        );
        let error = error.to_string();
        assert!(error.contains(name), "{name}={value}: {error}");
        assert!(!error.contains("rate provider"), "{name}={value}: {error}");
    }
    cluster
        .with_envs(&[
            ("CURRENCY_DEFAULT", "eur"),
            ("CURRENCY_SUPPORTED", "usd, EUR"),
            ("CURRENCY_LOCALE", "de_CH"),
            ("CURRENCY_REFRESH", "*/30 * * * *"),
        ])
        .boot()
        .await
        .unwrap();
}

/// The refresh runs daily at 17:00 UTC, after the ECB publishes, on one server; or as often as
/// `CURRENCY_REFRESH` says.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_refresh_is_scheduled_daily_on_one_server_or_as_configured() {
    let cluster = cluster(1).await;
    let task = |app: &Application| {
        let app = app.clone();
        async move {
            let listed = app.command("schedule:list --json").await;
            let tasks: serde_json::Value = serde_json::from_str(listed.output()).unwrap();
            let task = tasks
                .as_array()
                .unwrap()
                .iter()
                .find(|task| {
                    task["command"]
                        .as_str()
                        .unwrap()
                        .ends_with("currency:refresh")
                })
                .unwrap()
                .clone();
            (
                task["expression"].as_str().unwrap().to_owned(),
                task["on_one_server"].as_bool().unwrap(),
            )
        }
    };
    assert_eq!(task(cluster.app()).await, ("0 17 * * *".to_owned(), true));
    for (setting, expression) in [
        ("hourly", "0 * * * *"),
        ("daily", "0 17 * * *"),
        ("*/30 * * * *", "*/30 * * * *"),
    ] {
        let app = cluster.with_envs(&[("CURRENCY_REFRESH", setting)]);
        assert_eq!(task(&app).await, (expression.to_owned(), true), "{setting}");
    }
}

/// Every server runs the scheduler each minute; at 17:00 one of them refreshes, as they share a
/// cache store, so the provider is called once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_scheduled_refresh_runs_on_one_server_of_many() {
    let cluster = cluster_with(4, |builder, _| builder.with_env("CACHE_STORE", "database")).await;
    ecb_rates(&cluster.rates);
    let five = "2026-12-10T17:00:00Z".parse::<Timestamp>().unwrap();
    for app in &cluster.apps {
        app.travel_to(five);
    }
    let runs: Vec<_> = cluster
        .apps
        .iter()
        .cloned()
        .map(|app| {
            tokio::spawn(async move {
                app.command("schedule:run").await.assert_successful();
            })
        })
        .collect();
    for run in runs {
        run.await.expect("a scheduler panicked");
    }
    assert_eq!(cluster.rates.fetches(), 1);
    cluster
        .on(3, async || assert_eq!(stored_rates().await.len(), 5))
        .await;
}

/// A test of an application set up as the README's Install says swaps its rate providers for a
/// fake, and stores the fake's rates without a refresh or the clock.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_test_fakes_the_rates_of_an_application_set_up_as_install_says() {
    let cluster = cluster(1).await;
    let app = cluster.with_envs(&[]);
    let rates = ExchangeRate::fake(&app)
        .rates(TODAY, "EUR", [("USD", "1.0855")])
        .rates(date(2026, 12, 4), "EUR", [("USD", "1.0801")]);
    app.scope(async || {
        rates.store().await.unwrap();
        let rate = ExchangeRate::find("EUR", "USD").await.unwrap();
        assert_eq!(
            (rate.value.to_string(), rate.provider.as_str()),
            ("1.0855".into(), "fake")
        );
        let then = money("100", "EUR")
            .convert("USD", Rounding::HalfUp)
            .on(date(2026, 12, 6))
            .await
            .unwrap();
        assert_eq!(then.money, money("108.01", "USD"));
    })
    .await;
    assert_eq!(rates.fetches(), 0);
    app.command("currency:refresh")
        .await
        .assert_successful()
        .assert_error_output_contains("fake: stored 1 rates for 2026-12-10.");
    assert_eq!(rates.fetches(), 1);
    rates.fail("503 Service Unavailable");
    app.command("currency:refresh").await.assert_failed();
}
