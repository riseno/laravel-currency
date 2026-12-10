use icu_decimal::input::Decimal as Digits;
use icu_decimal::provider::{Baked as DecimalData, DecimalDigitsV1, DecimalSymbolsV1};
use icu_experimental::dimension::currency::CurrencyType;
use icu_experimental::dimension::currency::formatter::CurrencyFormatter;
use icu_experimental::dimension::provider::currency::essentials::CurrencyEssentialsV1;
use icu_experimental::dimension::provider::currency::fractions::{
    CurrencyFractions, CurrencyFractionsV1, FractionInfo,
};
use icu_experimental::dimension::provider::currency::no_currency::CurrencyPatternsNoCurrencyV1;
use icu_experimental::dimension::provider::currency::symbols::{
    CurrencyDecimalSymbolsV1, CurrencySymbolsV1,
};
use icu_experimental::provider::Baked as CurrencyData;
use icu_locale::{Locale, locale};
use icu_provider::prelude::*;

use super::Money;
use crate::CurrencyConfig;

/// The code ICU formats a defined currency under, which the currency's own code then replaces.
const STAND_IN: &str = "XXX";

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
    /// and text that isn't a locale is read as `en`. A currency without a symbol in the locale,
    /// or one the application defined, shows its code where the symbol goes (`CHF 5.00`).
    ///
    /// The amount is never rounded: where CLDR shows a currency with fewer decimals than ISO
    /// 4217 gives it (HUF, IQD), an amount that has them shows them.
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
    /// assert_eq!(Money::of("1.50", "HUF")?.format_locale("en"), "HUF\u{a0}1.50");
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[must_use]
    pub fn format_locale(self, locale: &str) -> String {
        let locale: Locale = locale.replace('_', "-").parse().unwrap_or(locale!("en"));
        let prefs = (&locale).into();
        let digits: Digits = self.major().parse().expect("plain digits parse");
        let iso = CurrencyType::try_from_str(&self.currency.code().to_ascii_lowercase())
            .ok()
            .filter(|_| self.currency.is_iso());
        let data = Cldr {
            decimals: self.shown_decimals(iso),
        };
        // ponytail: a formatter is built per call (microseconds); cache them per locale and
        // currency if a page formats thousands of amounts.
        let formatted = match iso {
            Some(code) => {
                CurrencyFormatter::try_new_symbol_unstable(&data, prefs, code, Default::default())
                    .map(|formatter| formatter.format_fixed_decimal(&digits).to_string())
            }
            None => CurrencyFormatter::try_new_code_unstable(
                &data,
                prefs,
                CurrencyType::try_from_str(STAND_IN).expect("a currency code"),
                Default::default(),
            )
            .map(|formatter| {
                formatter
                    .format_fixed_decimal(&digits)
                    .to_string()
                    .replace(STAND_IN, self.currency.code())
            }),
        };
        formatted.unwrap_or_else(|_| self.to_string())
    }

    /// How many decimals to show: CLDR's for the currency when they show the amount exactly,
    /// else the currency's own.
    fn shown_decimals(self, iso: Option<CurrencyType>) -> u8 {
        let own = self.currency.decimals();
        let Some(code) = iso else {
            return own;
        };
        let cldr = DataProvider::<CurrencyFractionsV1>::load(&CurrencyData, Default::default())
            .map_or(own, |fractions| {
                fractions.payload.get().resolve(code).digits
            });
        let exact = cldr >= own || self.amount % 10_i64.pow(u32::from(own - cldr)) == 0;
        if exact { cldr } else { own }
    }
}

/// CLDR's data as ICU4X compiles it, but with the currency shown to `decimals` decimals, as ICU
/// would otherwise round the amount to CLDR's own, and with a missing symbol quietly the code:
/// ICU's debug builds print every miss to stderr.
struct Cldr {
    decimals: u8,
}

macro_rules! quietly {
    ($data:ident: $($marker:ty),+) => {$(
        impl DataProvider<$marker> for Cldr {
            fn load(&self, mut request: DataRequest) -> Result<DataResponse<$marker>, DataError> {
                request.metadata.silent = true;
                $data.load(request)
            }
        }
    )+};
}

quietly!(CurrencyData: CurrencyEssentialsV1, CurrencySymbolsV1, CurrencyPatternsNoCurrencyV1, CurrencyDecimalSymbolsV1);
quietly!(DecimalData: DecimalSymbolsV1, DecimalDigitsV1);

impl DataProvider<CurrencyFractionsV1> for Cldr {
    fn load(&self, _: DataRequest) -> Result<DataResponse<CurrencyFractionsV1>, DataError> {
        Ok(DataResponse {
            metadata: Default::default(),
            payload: DataPayload::from_owned(CurrencyFractions {
                fractions: Default::default(),
                default: FractionInfo {
                    digits: self.decimals,
                    ..Default::default()
                },
            }),
        })
    }
}
