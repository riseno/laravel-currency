use std::sync::Arc;

use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;

use crate::console::RefreshCommand;
use crate::http::keep_visitor_currency;
use crate::providers::Providers;
use crate::{CurrencyConfig, RateProvider};

laravel::db::migrations!(pub(crate) fn migrations = "database/migrations");

/// Registers the package: its settings, the `currency_exchange_rates` table, the
/// `currency:refresh` command, scheduled as `CURRENCY_REFRESH` says (daily at 17:00 UTC by
/// default) on one of the servers that run the scheduler, the rate providers, and with the
/// `minijinja` feature the `money` filter.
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

    /// Uses this rate provider, such as one of your own. Providers given here replace
    /// `CURRENCY_PROVIDERS`, and lookups try them in the order given. Tests swap them all for a
    /// fake with [`ExchangeRate::fake`](crate::ExchangeRate::fake).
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
        // One server refreshes, to save the provider's calls; a refresh that runs twice anyway
        // (servers without a shared cache store) stores the same rows. A setting that isn't a
        // schedule stops the application in `boot`, with its own message.
        let config = app.config().section::<CurrencyConfig>();
        let cron = config.refresh_cron().unwrap_or("0 17 * * *").to_owned();
        app.schedule()
            .command("currency:refresh")
            .cron(cron)
            .on_one_runner();
        // For `rules::amount().currency_of_visitor()`, which has no request of its own.
        app.middleware()
            .web(|web| {
                web.append(keep_visitor_currency);
            })
            .api(|api| {
                api.append(keep_visitor_currency);
            });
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
