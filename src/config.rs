use std::fmt;

use laravel::config::Section;

use crate::Error;

/// The package's settings, read from the environment. Change them in `with_config` with
/// `config.section_mut::<CurrencyConfig>()`.
///
/// | Variable | Default | What it sets |
/// | --- | --- | --- |
/// | `CURRENCY_DEFAULT` | `USD` | The visitor's currency when nothing else tells it |
/// | `CURRENCY_SUPPORTED` | (any) | The currencies a visitor may get, separated by commas |
/// | `CURRENCY_LOCALE` | `en` | The locale [`Money::format`](crate::Money::format) and the `money` filter use |
/// | `CURRENCY_PROVIDERS` | `ecb` | The rate providers, in the order lookups try them |
/// | `CURRENCY_MAX_RATE_AGE` | `7` | How many days a rate may be older than the date it's used for, 0 to 3650 |
/// | `CURRENCY_CACHE_TTL` | `3600` | How many seconds a provider's rates for a date stay cached |
/// | `OPEN_EXCHANGE_RATES_APP_ID` | | The Open Exchange Rates app id |
/// | `FIXER_ACCESS_KEY` | | The Fixer access key |
/// | `FIXER_URL` | `https://data.fixer.io/api` | Fixer's API |
/// | `FIXER_ALLOW_HTTP` | `false` | Whether Fixer may run over `http://`, as its free plan only answers there: the access key then travels in the clear and anyone on the way can change the rates |
///
/// ```no_run
/// use laravel::Application;
/// use laravel_currency::CurrencyConfig;
///
/// let app = Application::configure().with_config(|config, _| {
///     config.section_mut::<CurrencyConfig>().locale = "de-DE".to_owned();
/// });
/// # let _ = app;
/// ```
#[derive(Clone, Section)]
#[non_exhaustive]
pub struct CurrencyConfig {
    /// The visitor's currency when nothing else tells it.
    #[env("CURRENCY_DEFAULT", default = "USD")]
    pub default: String,
    /// The currencies a visitor may get; empty for any.
    #[env("CURRENCY_SUPPORTED", separator = ",")]
    pub supported: Vec<String>,
    /// The locale money is formatted in.
    #[env("CURRENCY_LOCALE", default = "en")]
    pub locale: String,
    /// The rate providers by name (`ecb`, `open_exchange_rates`, `fixer`), in the order lookups
    /// try them; `ecb` when empty. Providers given to the service provider replace them.
    #[env("CURRENCY_PROVIDERS", separator = ",")]
    pub providers: Vec<String>,
    /// How many days a rate may be older than the date it's used for, 0 to 3650.
    #[env("CURRENCY_MAX_RATE_AGE", default = 7)]
    pub max_rate_age: i64,
    /// How many seconds a provider's rates for a date stay cached.
    #[env("CURRENCY_CACHE_TTL", default = 3600)]
    pub cache_ttl: u64,
    /// The Open Exchange Rates app id.
    #[env("OPEN_EXCHANGE_RATES_APP_ID")]
    pub open_exchange_rates_app_id: Option<String>,
    /// The Fixer access key.
    #[env("FIXER_ACCESS_KEY")]
    pub fixer_access_key: Option<String>,
    /// Fixer's API.
    #[env("FIXER_URL", default = "https://data.fixer.io/api")]
    pub fixer_url: String,
    /// Whether Fixer may run over `http://`, sending its access key in the clear and taking
    /// rates anyone on the way could have changed. Its free plan only answers on `http://`.
    #[env("FIXER_ALLOW_HTTP")]
    pub fixer_allow_http: bool,
}

impl CurrencyConfig {
    /// The settings lookups can't work with, as the error that stops the application starting.
    pub(crate) fn check(&self) -> Result<(), Error> {
        if (0..=3650).contains(&self.max_rate_age) {
            return Ok(());
        }
        Err(Error::Provider {
            provider: "laravel-currency".to_owned(),
            message: format!(
                "CURRENCY_MAX_RATE_AGE is {}: set it to a number of days from 0 to 3650",
                self.max_rate_age
            ),
        })
    }
}

impl fmt::Debug for CurrencyConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redacted = |key: &Option<String>| key.as_ref().map(|_| "[redacted]");
        f.debug_struct("CurrencyConfig")
            .field("default", &self.default)
            .field("supported", &self.supported)
            .field("locale", &self.locale)
            .field("providers", &self.providers)
            .field("max_rate_age", &self.max_rate_age)
            .field("cache_ttl", &self.cache_ttl)
            .field(
                "open_exchange_rates_app_id",
                &redacted(&self.open_exchange_rates_app_id),
            )
            .field("fixer_access_key", &redacted(&self.fixer_access_key))
            .field("fixer_url", &self.fixer_url)
            .field("fixer_allow_http", &self.fixer_allow_http)
            .finish()
    }
}
