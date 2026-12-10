use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::{LazyLock, RwLock};

use laravel::db::{Decode, Nullable, Row, Value};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::iso::{COUNTRIES, CURRENCIES};
use crate::Error;

/// A currency: an ISO 4217 one, or one the application defines, such as loyalty points.
///
/// It's `Copy`, compares by code, and stores, serializes and displays as its code. Look one up
/// with [`Currency::of`]; money's constructors take codes directly.
///
/// ```
/// use laravel_currency::Currency;
///
/// let yen = Currency::of("JPY")?;
///
/// assert_eq!(yen.code(), "JPY");
/// assert_eq!(yen.decimals(), 0);
/// assert_eq!(Currency::of("usd")?.code(), "USD"); // any case, as Stripe writes them
/// # Ok::<_, laravel_currency::Error>(())
/// ```
#[derive(Clone, Copy)]
pub struct Currency(&'static Info);

struct Info {
    code: &'static str,
    decimals: u8,
    name: &'static str,
    iso: bool,
}

static ISO: LazyLock<Vec<Info>> = LazyLock::new(|| {
    CURRENCIES
        .iter()
        .map(|&(code, decimals, name)| Info {
            code,
            decimals,
            name,
            iso: true,
        })
        .collect()
});

/// The application's own currencies. Each is leaked once, when it's defined, so a `Currency` is
/// a plain reference.
static DEFINED: LazyLock<RwLock<BTreeMap<String, &'static Info>>> = LazyLock::new(RwLock::default);

impl Currency {
    /// The currency with this code, in any case.
    ///
    /// ```
    /// use laravel_currency::{Currency, Error};
    ///
    /// assert_eq!(Currency::of("eur")?.name(), "Euro");
    /// assert!(matches!(Currency::of("XYZ"), Err(Error::UnknownCurrency { .. })));
    /// # Ok::<_, Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::UnknownCurrency`] when it's neither ISO 4217 nor defined.
    pub fn of(code: &str) -> Result<Self, Error> {
        let upper = code.trim().to_ascii_uppercase();
        if let Ok(at) = ISO.binary_search_by(|info| info.code.cmp(&upper)) {
            return Ok(Self(&ISO[at]));
        }
        let defined = DEFINED
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        defined
            .get(&upper)
            .map(|info| Self(info))
            .ok_or_else(|| Error::UnknownCurrency {
                code: code.to_owned(),
            })
    }

    /// Defines a currency of the application's own, such as loyalty points, with its number of
    /// decimals. Define it once at startup, before anything reads it from the database; defining
    /// it again with the same decimals returns it.
    ///
    /// ```
    /// use laravel_currency::{Currency, Money};
    ///
    /// let points = Currency::define("PTS", 0)?;
    ///
    /// assert_eq!(Money::of(1250, "PTS")?.amount, 1250);
    /// assert_eq!(points.decimals(), 0);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::InvalidCurrencyCode`] for a code that isn't 3 to 8 capital letters or digits,
    /// or is ISO 4217's, and [`Error::CurrencyConflict`] when it was defined with other decimals.
    pub fn define(code: &str, decimals: u8) -> Result<Self, Error> {
        let valid = (3..=8).contains(&code.len())
            && code
                .bytes()
                .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
            && ISO.binary_search_by(|info| info.code.cmp(code)).is_err()
            && decimals <= 18;
        if !valid {
            return Err(Error::InvalidCurrencyCode {
                code: code.to_owned(),
            });
        }
        let mut defined = DEFINED
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(info) = defined.get(code) {
            return if info.decimals == decimals {
                Ok(Self(info))
            } else {
                Err(Error::CurrencyConflict {
                    code: code.to_owned(),
                    decimals: info.decimals,
                })
            };
        }
        let code: &'static str = Box::leak(code.to_owned().into_boxed_str());
        let info = Box::leak(Box::new(Info {
            code,
            decimals,
            name: code,
            iso: false,
        }));
        defined.insert(code.to_owned(), info);

        Ok(Self(info))
    }

    /// The currency a country uses, by its ISO 3166 code, such as `CH` for Swiss francs.
    ///
    /// ```
    /// use laravel_currency::Currency;
    ///
    /// assert_eq!(Currency::for_country("ch").map(|c| c.code()), Some("CHF"));
    /// assert_eq!(Currency::for_country("XX"), None);
    /// ```
    #[must_use]
    pub fn for_country(country: &str) -> Option<Self> {
        let country = country.trim().to_ascii_uppercase();
        let at = COUNTRIES
            .binary_search_by(|(code, _)| (*code).cmp(&country))
            .ok()?;
        Self::of(COUNTRIES[at].1).ok()
    }

    /// The code, such as `USD`.
    ///
    /// ```
    /// assert_eq!(laravel_currency::Currency::of("usd")?.code(), "USD");
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[must_use]
    pub fn code(self) -> &'static str {
        self.0.code
    }

    /// How many decimals its minor unit has: 2 for USD's cents, 0 for JPY, 3 for KWD's fils.
    ///
    /// ```
    /// assert_eq!(laravel_currency::Currency::of("KWD")?.decimals(), 3);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[must_use]
    pub fn decimals(self) -> u8 {
        self.0.decimals
    }

    /// Its English name in ISO 4217, such as `US Dollar`, or the code of a defined currency.
    ///
    /// ```
    /// assert_eq!(laravel_currency::Currency::of("USD")?.name(), "US Dollar");
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[must_use]
    pub fn name(self) -> &'static str {
        self.0.name
    }

    /// Whether it's an ISO 4217 currency rather than one the application defined.
    ///
    /// ```
    /// assert!(laravel_currency::Currency::of("USD")?.is_iso());
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[must_use]
    pub fn is_iso(self) -> bool {
        self.0.iso
    }
}

/// What money's constructors take as a currency: a code (`"USD"`, any case) or a [`Currency`].
///
/// ```
/// use laravel_currency::{Currency, Money};
///
/// let usd = Currency::of("USD")?;
///
/// assert_eq!(Money::of_minor(100, usd)?, Money::of_minor(100, "usd")?);
/// # Ok::<_, laravel_currency::Error>(())
/// ```
pub trait IntoCurrency {
    /// The currency, or [`Error::UnknownCurrency`].
    ///
    /// # Errors
    ///
    /// [`Error::UnknownCurrency`] for a code that isn't a currency.
    fn into_currency(self) -> Result<Currency, Error>;
}

impl IntoCurrency for Currency {
    fn into_currency(self) -> Result<Currency, Error> {
        Ok(self)
    }
}

impl IntoCurrency for &Currency {
    fn into_currency(self) -> Result<Currency, Error> {
        Ok(*self)
    }
}

impl IntoCurrency for &str {
    fn into_currency(self) -> Result<Currency, Error> {
        Currency::of(self)
    }
}

impl IntoCurrency for String {
    fn into_currency(self) -> Result<Currency, Error> {
        Currency::of(&self)
    }
}

impl IntoCurrency for &String {
    fn into_currency(self) -> Result<Currency, Error> {
        Currency::of(self)
    }
}

impl PartialEq for Currency {
    fn eq(&self, other: &Self) -> bool {
        self.0.code == other.0.code
    }
}

impl Eq for Currency {}

impl std::hash::Hash for Currency {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.0.code.hash(state);
    }
}

impl PartialOrd for Currency {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Currency {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.code.cmp(other.0.code)
    }
}

impl fmt::Display for Currency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0.code)
    }
}

impl fmt::Debug for Currency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0.code)
    }
}

impl Serialize for Currency {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.0.code)
    }
}

impl<'de> Deserialize<'de> for Currency {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let code = Cow::<str>::deserialize(deserializer)?;
        Self::of(&code).map_err(serde::de::Error::custom)
    }
}

// A currency column is its code as text, read back in any case, so rows that Stripe-style
// lowercase codes wrote still load.

impl From<Currency> for Value<'_> {
    fn from(currency: Currency) -> Self {
        Value::Text(Some(Cow::Borrowed(currency.0.code)))
    }
}

impl From<&Currency> for Value<'_> {
    fn from(currency: &Currency) -> Self {
        (*currency).into()
    }
}

impl Nullable for Currency {
    fn null() -> Value<'static> {
        Value::Text(None)
    }
}

impl Decode for Currency {
    fn decode(row: &Row, index: usize) -> laravel::Result<Self> {
        Ok(Self::of(&String::decode(row, index)?)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_iso_table_is_sorted_and_complete() {
        assert!(CURRENCIES.windows(2).all(|pair| pair[0].0 < pair[1].0));
        assert!(COUNTRIES.windows(2).all(|pair| pair[0].0 < pair[1].0));
        assert!(COUNTRIES.iter().all(|(_, code)| Currency::of(code).is_ok()));
        assert_eq!(CURRENCIES.len(), 165);
    }

    #[test]
    fn minor_units_follow_iso_4217() {
        for (code, decimals) in [
            ("USD", 2),
            ("JPY", 0),
            ("ISK", 0),
            ("UGX", 0),
            ("KWD", 3),
            ("CLF", 4),
            ("HUF", 2),
        ] {
            assert_eq!(Currency::of(code).unwrap().decimals(), decimals, "{code}");
        }
    }

    #[test]
    fn defined_currencies_are_checked() {
        assert!(matches!(
            Currency::define("USD", 2),
            Err(Error::InvalidCurrencyCode { .. })
        ));
        assert!(matches!(
            Currency::define("pts", 0),
            Err(Error::InvalidCurrencyCode { .. })
        ));
        Currency::define("MILES", 0).unwrap();
        assert!(matches!(
            Currency::define("MILES", 2),
            Err(Error::CurrencyConflict { decimals: 0, .. })
        ));
        assert_eq!(Currency::of("miles").unwrap().code(), "MILES");
        assert!(!Currency::of("MILES").unwrap().is_iso());
    }
}
