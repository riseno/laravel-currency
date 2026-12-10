use laravel::db;
use serde::{Deserialize, Serialize};

use super::{IntoCurrency, Money, Rounding};

/// A price list: one price per currency, the first being the base that other currencies are
/// converted from when they have no price of their own.
///
/// A model field of this type is a JSON column, a list of money:
/// `[{"amount":4900,"currency":"USD"},{"amount":4500,"currency":"EUR"}]`.
///
/// ```
/// use laravel_currency::{Money, Prices};
///
/// let prices = Prices::new(Money::of("49.00", "USD")?).set(Money::of("45.00", "EUR")?);
///
/// assert_eq!(prices.get("EUR"), Some(Money::of("45.00", "EUR")?));
/// assert_eq!(prices.get("GBP"), None); // `in_currency` converts it from USD
/// assert_eq!(prices.base(), Money::of("49.00", "USD")?);
/// # Ok::<_, laravel_currency::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, db::Json)]
#[serde(try_from = "Vec<Money>")]
pub struct Prices(Vec<Money>);

impl Prices {
    /// A price list with its base price.
    ///
    /// ```
    /// use laravel_currency::{Money, Prices};
    ///
    /// let prices = Prices::new(Money::of(10, "USD")?);
    ///
    /// assert_eq!(prices.all().len(), 1);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[must_use]
    pub fn new(base: Money) -> Self {
        Self(vec![base])
    }

    /// The list with `price` as its price in that currency, replacing any it had.
    ///
    /// ```
    /// use laravel_currency::{Money, Prices};
    ///
    /// let prices = Prices::new(Money::of(10, "USD")?)
    ///     .set(Money::of(9, "EUR")?)
    ///     .set(Money::of(8, "EUR")?);
    ///
    /// assert_eq!(prices.get("EUR"), Some(Money::of(8, "EUR")?));
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[must_use]
    pub fn set(mut self, price: Money) -> Self {
        match self.0.iter_mut().find(|set| set.currency == price.currency) {
            Some(set) => *set = price,
            None => self.0.push(price),
        }
        self
    }

    /// The price set in `currency`, if there is one. An unknown code has none.
    ///
    /// ```
    /// use laravel_currency::{Money, Prices};
    ///
    /// let prices = Prices::new(Money::of(10, "USD")?);
    ///
    /// assert_eq!(prices.get("usd"), Some(Money::of(10, "USD")?));
    /// assert_eq!(prices.get("nope"), None);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[must_use]
    pub fn get(&self, currency: impl IntoCurrency) -> Option<Money> {
        let currency = currency.into_currency().ok()?;
        self.0
            .iter()
            .copied()
            .find(|price| price.currency == currency)
    }

    /// The base price, which currencies without a price are converted from.
    ///
    /// ```
    /// use laravel_currency::{Money, Prices};
    ///
    /// assert_eq!(Prices::new(Money::of(10, "USD")?).base().currency.code(), "USD");
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[must_use]
    pub fn base(&self) -> Money {
        self.0[0]
    }

    /// Every price, the base first.
    ///
    /// ```
    /// use laravel_currency::{Money, Prices};
    ///
    /// let prices = Prices::new(Money::of(10, "USD")?).set(Money::of(9, "EUR")?);
    ///
    /// assert_eq!(prices.all()[1], Money::of(9, "EUR")?);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[must_use]
    pub fn all(&self) -> &[Money] {
        &self.0
    }

    /// The price in `currency`: the one set for it, or else the base price converted at the
    /// latest stored rate and rounded as you say.
    ///
    /// ```no_run
    /// use laravel_currency::{Money, Prices, Rounding};
    ///
    /// # async fn example() -> laravel::Result<()> {
    /// let prices = Prices::new(Money::of("49.00", "USD")?).set(Money::of("45.00", "EUR")?);
    ///
    /// let eur = prices.in_currency("EUR", Rounding::Up).await?; // 45.00, as set
    /// let gbp = prices.in_currency("GBP", Rounding::Up).await?; // 49.00 USD at today's rate
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::UnknownCurrency`](crate::Error::UnknownCurrency),
    /// [`Error::NoRate`](crate::Error::NoRate), and database errors.
    pub async fn in_currency(
        &self,
        currency: impl IntoCurrency,
        rounding: Rounding,
    ) -> laravel::Result<Money> {
        let currency = currency.into_currency()?;
        match self.get(currency) {
            Some(price) => Ok(price),
            None => Ok(self.base().convert(currency, rounding).await?.money),
        }
    }
}

impl TryFrom<Vec<Money>> for Prices {
    type Error = &'static str;

    fn try_from(prices: Vec<Money>) -> Result<Self, Self::Error> {
        let Some(&base) = prices.first() else {
            return Err(
                "a price list has at least one price, its base: store [] as Prices::new(base)",
            );
        };
        Ok(prices.into_iter().skip(1).fold(Self::new(base), Self::set))
    }
}
