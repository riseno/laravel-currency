use std::sync::Arc;

use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;

use crate::console::RefreshCommand;
use crate::providers::Providers;
use crate::{CurrencyConfig, RateProvider};

laravel::db::migrations!(pub(crate) fn migrations = "database/migrations");

/// Registers the package: its settings, the `currency_exchange_rates` table, the
/// `currency:refresh` command, scheduled daily at 17:00 on every server that runs the scheduler
/// (it's safe on all of them at once), the rate providers, and with the `minijinja` feature the
/// `money` filter.
///
/// ```no_run
/// use laravel::Application;
/// use laravel_currency::CurrencyServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(CurrencyServiceProvider::new());
/// });
/// # let _ = app;
/// ```
#[derive(Clone, Default)]
pub struct CurrencyServiceProvider {
    providers: Vec<Arc<dyn RateProvider>>,
}

impl CurrencyServiceProvider {
    /// The provider, with the rate providers `CURRENCY_PROVIDERS` names (`ecb` by default).
    ///
    /// ```
    /// let provider = laravel_currency::CurrencyServiceProvider::new();
    /// ```
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Uses this rate provider, such as a [`FakeProvider`](crate::FakeProvider) in tests or one
    /// of your own. Providers given here replace `CURRENCY_PROVIDERS`, and lookups try them in
    /// the order given.
    ///
    /// ```
    /// use laravel_currency::{CurrencyServiceProvider, Ecb, FakeProvider};
    ///
    /// let provider = CurrencyServiceProvider::new()
    ///     .provider(Ecb::new())
    ///     .provider(FakeProvider::named("treasury"));
    /// ```
    #[must_use]
    pub fn provider(mut self, provider: impl RateProvider) -> Self {
        self.providers.push(Arc::new(provider));
        self
    }
}

impl ServiceProvider for CurrencyServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.migrations().add(migrations());
        let given = self.providers.clone();
        app.singleton(move |app| {
            let given = given.clone();
            async move {
                if given.is_empty() {
                    Ok(Providers::from_config(
                        app.config().section::<CurrencyConfig>(),
                    )?)
                } else {
                    Ok(Providers(given))
                }
            }
        });
        app.commands().add::<RefreshCommand>();
        app.schedule().command("currency:refresh").daily_at("17:00");
        #[cfg(feature = "minijinja")]
        app.views().minijinja(crate::views::register);
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        // Settings lookups can't use, and a provider named without its key, stop the application
        // here, not at the first lookup.
        app.config().section::<CurrencyConfig>().check()?;
        app.resolve::<Providers>().await?;
        Ok(())
    }
}
