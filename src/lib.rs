#![doc = include_str!("../README.md")]

mod config;
mod console;
mod database;
mod error;
mod http;
mod models;
mod money;
mod providers;
mod service_provider;
mod validation;
#[cfg(feature = "minijinja")]
mod views;

pub use config::CurrencyConfig;
pub use console::RefreshCommand;
pub use database::MoneyBlueprint;
pub use error::Error;
pub use http::VisitorCurrency;
pub use models::{Conversion, Convert, ExchangeRate, FindRate, Refresh, Refreshed};
pub use money::{
    Currency, ExactMoney, IntoCurrency, IntoNumeric, Money, MoneyColumns, Numeric, Prices,
    PricesColumns, Rounding,
};
pub use providers::{Ecb, FakeProvider, Fixer, OpenExchangeRates, RateProvider, RateTable};
pub use service_provider::CurrencyServiceProvider;

/// For implementing [`RateProvider`] without adding `async-trait` yourself.
pub use async_trait::async_trait;

/// Validation rules: [`rules::currency()`] and [`rules::amount()`].
pub mod rules {
    pub use crate::validation::{AmountRule, CurrencyRule, amount, currency};
}

/// What most code needs: `use laravel_currency::prelude::*;`.
pub mod prelude {
    pub use crate::{
        Currency, CurrencyServiceProvider, Error, ExactMoney, ExchangeRate, Money, MoneyBlueprint,
        Prices, Rounding, VisitorCurrency, rules,
    };
}
