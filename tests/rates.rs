//! Exchange rates: refreshing them on every server at once, looking them up, converting with
//! provenance, and the real providers' answers, recorded, through the HTTP client's fake.

mod common;

use common::{TODAY, cluster, cluster_of, ecb_rates, money};
use laravel::db::{self, col};
use laravel::http::client;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use laravel::time::civil::date;
use laravel_currency::{Error, ExchangeRate, FakeProvider, Rounding};

const TABLE: &str = "currency_exchange_rates";

async fn stored_rates() -> Vec<(String, String, String, Decimal)> {
    db::table(TABLE)
        .order_by("provider")
        .order_by("date")
        .order_by("quote")
        .select(["provider", "base", "quote", "rate"])
        .get::<(String, String, String, Decimal)>()
        .await
        .unwrap()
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
        .assert_error_output_contains("isn't one of the application's providers");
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
            let row: Option<Decimal> = db::table(TABLE)
                .filter(col("quote").eq("USD"))
                .value("rate")
                .await
                .unwrap();
            assert_eq!(row.unwrap().normalized().to_string(), "1.0999");
        })
        .await;
}
