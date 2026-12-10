use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use laravel::time::civil::Date;

use super::{RateProvider, RateTable, failed};

/// Rates you set, for tests and for fixed rates of your own, that never touch the network.
/// Clones share their rates, so a test can change them after the application has one.
///
/// In a test, [`ExchangeRate::fake`](crate::ExchangeRate::fake) swaps one in for the
/// application's providers. [`store`](Self::store) then stores its rates, or `currency:refresh`
/// fetches them.
///
/// ```no_run
/// use laravel::time::today;
/// use laravel_currency::ExchangeRate;
///
/// # async fn example(app: laravel::Application) -> laravel::Result<()> {
/// let rates = ExchangeRate::fake(&app)
///     .rates(today(), "EUR", [("USD", "1.0855"), ("GBP", "0.83418")]);
/// rates.store().await?;
/// # Ok(()) }
/// ```
#[derive(Clone)]
pub struct FakeProvider {
    name: String,
    state: Arc<State>,
}

#[derive(Default)]
struct State {
    tables: Mutex<Vec<RateTable>>,
    failure: Mutex<Option<String>>,
    fetches: AtomicUsize,
}

impl FakeProvider {
    /// A provider named `fake`, with no rates yet.
    ///
    /// ```
    /// use laravel_currency::{FakeProvider, RateProvider};
    ///
    /// assert_eq!(FakeProvider::new().name(), "fake");
    /// ```
    #[must_use]
    pub fn new() -> Self {
        Self::named("fake")
    }

    /// A provider stored under another name, to stand in for a second provider.
    ///
    /// ```
    /// use laravel_currency::{FakeProvider, RateProvider};
    ///
    /// assert_eq!(FakeProvider::named("backup").name(), "backup");
    /// ```
    #[must_use]
    pub fn named(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            state: Arc::default(),
        }
    }

    /// Adds the rates of `base` on `date`, as decimal text, replacing any it had for that date.
    ///
    /// ```
    /// use laravel::time::civil::date;
    /// use laravel_currency::FakeProvider;
    ///
    /// let rates = FakeProvider::new().rates(date(2026, 12, 10), "USD", [("EUR", "0.92")]);
    /// ```
    ///
    /// # Panics
    ///
    /// On a currency or rate that isn't one, as a test's own data should be right.
    #[must_use]
    pub fn rates<'a>(
        self,
        date: Date,
        base: &str,
        rates: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Self {
        let table = rates.into_iter().fold(
            RateTable::new(date, base).expect("the fake's base is a currency"),
            |table, (quote, rate)| {
                table
                    .rate(quote, rate)
                    .expect("the fake's rates are currencies and decimals above zero")
            },
        );
        let mut tables = self.state.tables.lock().expect("the fake isn't poisoned");
        tables.retain(|other| other.date != date);
        tables.push(table);
        drop(tables);
        self
    }

    /// Makes every fetch fail with `message` until [`succeed`](Self::succeed), as a provider
    /// that's down.
    ///
    /// ```
    /// let rates = laravel_currency::FakeProvider::new();
    /// rates.fail("503 Service Unavailable");
    /// ```
    pub fn fail(&self, message: &str) {
        *self.state.failure.lock().expect("the fake isn't poisoned") = Some(message.to_owned());
    }

    /// Lets fetches succeed again.
    ///
    /// ```
    /// let rates = laravel_currency::FakeProvider::new();
    /// rates.fail("down");
    /// rates.succeed();
    /// ```
    pub fn succeed(&self) {
        *self.state.failure.lock().expect("the fake isn't poisoned") = None;
    }

    /// Stores the fake's rates for every date it has, as `currency:refresh` would one date at a
    /// time, without fetching and whatever the application's clock says. Lookups then find them:
    /// the latest within `CURRENCY_MAX_RATE_AGE` days of today, so date them `today()` or travel
    /// the clock to their date.
    ///
    /// ```no_run
    /// use laravel::time::today;
    /// use laravel_currency::ExchangeRate;
    ///
    /// # async fn example(app: laravel::Application) -> laravel::Result<()> {
    /// ExchangeRate::fake(&app)
    ///     .rates(today(), "EUR", [("USD", "1.0855")])
    ///     .store()
    ///     .await?;
    ///
    /// assert_eq!(ExchangeRate::find("EUR", "USD").await?.provider, "fake");
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// Database errors.
    pub async fn store(&self) -> laravel::Result<()> {
        let tables = self
            .state
            .tables
            .lock()
            .expect("the fake isn't poisoned")
            .clone();
        for table in &tables {
            crate::models::store(&self.name, table).await?;
        }
        Ok(())
    }

    /// How many times the application fetched from it.
    ///
    /// ```
    /// assert_eq!(laravel_currency::FakeProvider::new().fetches(), 0);
    /// ```
    #[must_use]
    pub fn fetches(&self) -> usize {
        self.state.fetches.load(Ordering::SeqCst)
    }
}

impl Default for FakeProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl RateProvider for FakeProvider {
    fn name(&self) -> &str {
        &self.name
    }

    async fn fetch(&self, date: Option<Date>) -> laravel::Result<RateTable> {
        self.state.fetches.fetch_add(1, Ordering::SeqCst);
        if let Some(message) = self
            .state
            .failure
            .lock()
            .expect("the fake isn't poisoned")
            .clone()
        {
            return Err(failed(&self.name, message));
        }
        let tables = self.state.tables.lock().expect("the fake isn't poisoned");
        tables
            .iter()
            .filter(|table| date.is_none_or(|date| table.date <= date))
            .max_by_key(|table| table.date)
            .cloned()
            .ok_or_else(|| failed(&self.name, "the fake has no rates for that date"))
    }
}
