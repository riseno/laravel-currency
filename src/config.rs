use laravel::config::Section;

/// The package's settings, read from the environment. Change them in `with_config` with
/// `config.section_mut::<CurrencyConfig>()`.
///
/// | Variable | Default | What it sets |
/// | --- | --- | --- |
/// | `CURRENCY_DEFAULT` | `USD` | The visitor's currency when nothing else tells it |
/// | `CURRENCY_SUPPORTED` | (any) | The currencies a visitor may get, separated by commas |
/// | `CURRENCY_LOCALE` | `en` | The locale [`Money::format`](crate::Money::format) and the `money` filter use |
/// | `CURRENCY_PROVIDERS` | `ecb` | The rate providers, in the order lookups try them |
/// | `CURRENCY_MAX_RATE_AGE` | `7` | How many days a rate may be older than the date it's used for |
/// | `CURRENCY_CACHE_TTL` | `3600` | How many seconds a provider's rates for a date stay cached |
/// | `OPEN_EXCHANGE_RATES_APP_ID` | | The Open Exchange Rates app id |
/// | `FIXER_ACCESS_KEY` | | The Fixer access key |
/// | `FIXER_URL` | `https://data.fixer.io/api` | Fixer's API (its free plan is `http://` only) |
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
#[derive(Clone, Debug, Section)]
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
    /// How many days a rate may be older than the date it's used for.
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
}
