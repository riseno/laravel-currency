//! Several application instances in one process, sharing one database the way separate servers
//! do: each `Application` has its own pool, container, clock and cache, and the database is the
//! only thing they share. Every test gets a database of its own, migrated for real.
//!
//! The database is SQLite in a file, or the server `TEST_DATABASE_URL` names, as CI's PostgreSQL
//! and MySQL jobs do: each test creates its own database there and drops it afterwards.

#![allow(dead_code, reason = "each test file uses some of these")]

use std::sync::atomic::{AtomicU64, Ordering};

use laravel::db;
use laravel::foundation::ApplicationBuilder;
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::{Date, date};
use laravel_currency::{CurrencyServiceProvider, FakeProvider, Money, Prices, RateProvider};

laravel::db::migrations!(fn migrations = "tests/migrations");

/// The day the tests run on, which the recorded rates are for.
pub const TODAY: Date = date(2026, 12, 10);

#[model]
pub struct Product {
    pub id: i64,
    pub name: String,
    #[embed]
    pub price: Money,
    #[embed]
    pub prices: Prices,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// Several instances of one application on one database.
pub struct Cluster {
    pub apps: Vec<Application>,
    /// The instances' rates, unless the cluster was started with providers of their own.
    pub rates: FakeProvider,
    url: String,
    database: Database,
}

enum Database {
    File(String),
    /// The server's URL and the database's name.
    Server(String, String),
}

impl Cluster {
    pub fn app(&self) -> &Application {
        &self.apps[0]
    }

    /// Runs `work` on instance `i`, as a request to that server would.
    pub async fn on<T>(&self, i: usize, work: impl AsyncFnOnce() -> T) -> T {
        self.apps[i % self.apps.len()].scope(work).await
    }

    /// Another instance on the same database, with `envs`, and the real providers they name
    /// instead of the fake.
    pub fn with_envs(&self, envs: &[(&str, &str)]) -> Application {
        let app = base(&self.url)
            .with_envs(envs.iter().copied())
            .with_providers(|providers| {
                providers.add(CurrencyServiceProvider::new());
            });
        on_today(app.create())
    }
}

impl Drop for Cluster {
    fn drop(&mut self) {
        match &self.database {
            Database::File(file) => {
                for suffix in ["", "-wal", "-shm"] {
                    let _ = std::fs::remove_file(format!("{file}{suffix}"));
                }
            }
            // On a runtime of its own, as `Drop` can't await, connected to the server's own
            // database, as a database can't be dropped from inside it.
            Database::Server(server, name) => {
                let (server, name) = (server.clone(), name.clone());
                let dropped = std::thread::spawn(move || {
                    let (maintenance, sql) = if server.starts_with("postgres") {
                        (
                            "postgres",
                            format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"),
                        )
                    } else {
                        ("mysql", format!("DROP DATABASE IF EXISTS `{name}`"))
                    };
                    let app = Application::configure()
                        .for_testing(env!("CARGO_MANIFEST_DIR"))
                        .with_env("DATABASE_URL", format!("{server}/{maintenance}"))
                        .create();
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .expect("a runtime to drop the database");
                    runtime.block_on(app.scope(async || {
                        db::default_connection()?
                            .query(db::AssertSqlSafe(sql))
                            .statement()
                            .await
                    }))
                });
                if let Ok(Err(error)) = dropped.join() {
                    eprintln!("couldn't drop the test database: {error}");
                }
            }
        }
    }
}

static DATABASES: AtomicU64 = AtomicU64::new(0);

/// A new database's URL: a file for SQLite, or a database on `TEST_DATABASE_URL`'s server.
fn new_database() -> (String, Database) {
    let name = format!(
        "currency_{}_{}",
        std::process::id(),
        DATABASES.fetch_add(1, Ordering::Relaxed)
    );
    match std::env::var("TEST_DATABASE_URL") {
        Ok(url) => {
            let (server, _) = url
                .rsplit_once('/')
                .expect("TEST_DATABASE_URL names a database");
            (
                format!("{server}/{name}"),
                Database::Server(server.to_owned(), name),
            )
        }
        Err(_) => {
            let file = std::env::temp_dir().join(format!("{name}.sqlite"));
            let file = file.to_string_lossy().into_owned();
            (
                format!("sqlite://{file}?mode=rwc&journal_mode=wal&busy_timeout=20000"),
                Database::File(file),
            )
        }
    }
}

fn base(url: &str) -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("DATABASE_URL", url), ("DB_MAX_CONNECTIONS", "4")])
        .with_migrations(migrations())
}

/// One instance's configuration, on `url`, fetching rates from `rates`.
pub fn configure(url: &str, rates: FakeProvider) -> ApplicationBuilder {
    base(url).with_providers(move |providers| {
        providers.add(CurrencyServiceProvider::new().provider(rates.clone()));
    })
}

/// The instance with its clock stopped on [`TODAY`], at noon UTC.
fn on_today(app: Application) -> Application {
    app.travel_to(
        "2026-12-10T12:00:00Z"
            .parse::<Timestamp>()
            .expect("a timestamp"),
    );
    app
}

/// `n` instances on a new, migrated database, fetching rates from one fake provider.
pub async fn cluster(n: usize) -> Cluster {
    cluster_with(n, |builder, _| builder).await
}

/// `n` instances on a new, migrated database, each configured further by `configure_each`.
pub async fn cluster_with(
    n: usize,
    configure_each: impl Fn(ApplicationBuilder, usize) -> ApplicationBuilder,
) -> Cluster {
    let rates = FakeProvider::new();
    start(rates.clone(), |url| {
        (0..n)
            .map(|i| configure_each(configure(url, rates.clone()), i))
            .collect()
    })
    .await
}

/// One instance fetching rates from `provider`, such as one that answers what a hostile feed
/// would.
pub async fn cluster_serving(provider: impl RateProvider + Clone) -> Cluster {
    start(FakeProvider::new(), |url| {
        vec![base(url).with_providers(move |providers| {
            providers.add(CurrencyServiceProvider::new().provider(provider.clone()));
        })]
    })
    .await
}

/// One instance for each provider, all named `fake`, as servers whose fetches got different
/// answers from one provider.
pub async fn cluster_of(rates: &[FakeProvider]) -> Cluster {
    start(FakeProvider::new(), |url| {
        rates
            .iter()
            .map(|rates| configure(url, rates.clone()))
            .collect()
    })
    .await
}

async fn start(
    rates: FakeProvider,
    builders: impl FnOnce(&str) -> Vec<ApplicationBuilder>,
) -> Cluster {
    let (url, database) = new_database();
    let apps: Vec<Application> = builders(&url)
        .into_iter()
        .map(|builder| on_today(builder.create()))
        .collect();
    apps[0]
        .command("migrate:fresh --force")
        .await
        .assert_successful();
    Cluster {
        apps,
        rates,
        url,
        database,
    }
}

/// The ECB's reference rates of 2026-12-10, as recorded, in the fake.
pub fn ecb_rates(rates: &FakeProvider) -> FakeProvider {
    rates.clone().rates(
        TODAY,
        "EUR",
        [
            ("USD", "1.0855"),
            ("JPY", "174.98"),
            ("GBP", "0.83418"),
            ("CHF", "0.9324"),
            ("ISK", "136.80"),
        ],
    )
}

pub fn money(amount: &str, currency: &str) -> Money {
    Money::of(amount, currency).expect("the test's money is money")
}
