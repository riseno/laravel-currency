use icu_decimal::DecimalFormatter;
use icu_decimal::input::Decimal as Digits;
use icu_experimental::dimension::currency::CurrencyType;
use icu_experimental::dimension::currency::formatter::CurrencyFormatter;
use icu_locale::{Locale, locale};

use super::Money;
use crate::CurrencyConfig;

impl Money {
    /// The amount for people, in the application's locale (`CURRENCY_LOCALE`, `en` outside an
    /// application): its symbol, separators and the symbol's place, from CLDR.
    ///
    /// ```
    /// use laravel_currency::Money;
    ///
    /// assert_eq!(Money::of("1234.5", "USD")?.format(), "$1,234.50");
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[must_use]
    pub fn format(self) -> String {
        let locale = laravel::context::Context::current()
            .and_then(|_| {
                laravel::config()
                    .get::<CurrencyConfig>()
                    .map(|config| config.locale.clone())
            })
            .unwrap_or_else(|| "en".to_owned());
        self.format_locale(&locale)
    }

    /// The amount for people in `locale`, such as `de-DE` or `fr_CH`. A locale CLDR doesn't have
    /// falls back as CLDR does (`de-AT` to `de`, an unknown language to CLDR's root, `US$ 5.00`),
    /// and text that isn't a locale is read as `en`.
    ///
    /// ```
    /// use laravel_currency::Money;
    ///
    /// let price = Money::of("1234.5", "EUR")?;
    ///
    /// assert_eq!(price.format_locale("de-DE"), "1.234,50\u{a0}€");
    /// assert_eq!(price.format_locale("en-IE"), "€1,234.50");
    /// assert_eq!(Money::of("1234567", "INR")?.format_locale("en-IN"), "₹12,34,567.00");
    /// assert_eq!(Money::of("5000", "JPY")?.format_locale("ja-JP"), "￥5,000");
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[must_use]
    pub fn format_locale(self, locale: &str) -> String {
        let locale: Locale = locale.replace('_', "-").parse().unwrap_or(locale!("en"));
        let digits: Digits = self.major().parse().expect("plain digits parse");
        // ponytail: a formatter is built per call (microseconds); cache them per locale and
        // currency if a page formats thousands of amounts.
        let symbol = CurrencyType::try_from_str(&self.currency.code().to_ascii_lowercase())
            .ok()
            .filter(|_| self.currency.is_iso())
            .and_then(|code| {
                CurrencyFormatter::try_new_symbol((&locale).into(), code, Default::default()).ok()
            });
        if let Some(formatter) = symbol {
            return formatter.format_fixed_decimal(&digits).to_string();
        }
        // A currency CLDR doesn't know, such as loyalty points: the locale's digits, then the code.
        match DecimalFormatter::try_new((&locale).into(), Default::default()) {
            Ok(formatter) => format!("{} {}", formatter.format(&digits), self.currency),
            Err(_) => self.to_string(),
        }
    }
}
