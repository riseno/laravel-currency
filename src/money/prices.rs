use std::borrow::Cow;
use std::fmt;

use laravel::db::{self, Decode, Nullable, Row, Value};
use serde::{Deserialize, Serialize};

use super::{Currency, IntoCurrency, Money, Rounding};

/// A price list: one price per currency, the first being the base that other currencies are
/// converted from when they have no price of their own.
///
/// A model field of this type marked `#[embed]` keeps the base in `<field>_amount` and
/// `<field>_currency`, as a [`Money`] field does, so `Product::price.amount.gt(..)` and
/// `Product::price.currency.eq(..)` filter by it, and the prices set in other currencies in
/// `<field>_others`, as JSON text. `table.prices("price")` adds the three columns. Its JSON is a
/// list of money, the base first: `[{"amount":4900,"currency":"USD"},{"amount":4500,"currency":"EUR"}]`.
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
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, db::Embed)]
#[serde(into = "Vec<Money>", try_from = "Vec<Money>")]
pub struct Prices {
    /// The base price's amount in minor units, as `<field>_amount` holds it.
    pub amount: i64,
    /// The base price's currency, as `<field>_currency` holds it.
    pub currency: Currency,
    others: Others,
}

/// The prices a list sets in currencies other than its base's, as `<field>_others` holds them:
/// a JSON list of money in a text column, which every database compares as text.
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct Others(Vec<Money>);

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
        Self {
            amount: base.amount,
            currency: base.currency,
            others: Others::default(),
        }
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
        if price.currency == self.currency {
            self.amount = price.amount;
            return self;
        }
        match self
            .others
            .0
            .iter_mut()
            .find(|set| set.currency == price.currency)
        {
            Some(set) => *set = price,
            None => self.others.0.push(price),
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
        self.all()
            .into_iter()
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
        Money {
            amount: self.amount,
            currency: self.currency,
        }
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
    pub fn all(&self) -> Vec<Money> {
        std::iter::once(self.base())
            .chain(self.others.0.iter().copied())
            .collect()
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
    /// let gbp = prices.in_currency("GBP", Rounding::Up).await?; // 49.00 USD converted to GBP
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
            return Err("a price list has at least one price, its base: send [base, ...]");
        };
        Ok(prices.into_iter().skip(1).fold(Self::new(base), Self::set))
    }
}

impl From<Prices> for Vec<Money> {
    fn from(prices: Prices) -> Self {
        prices.all()
    }
}

impl fmt::Debug for Prices {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Prices({:?})", self.all())
    }
}

impl From<Others> for Value<'_> {
    fn from(others: Others) -> Self {
        (&others).into()
    }
}

impl From<&Others> for Value<'_> {
    fn from(others: &Others) -> Self {
        let json = serde_json::to_string(&others.0).expect("money serializes");
        Value::Text(Some(Cow::Owned(json)))
    }
}

impl Nullable for Others {
    fn null() -> Value<'static> {
        Value::Text(None)
    }
}

impl Decode for Others {
    fn decode(row: &Row, index: usize) -> laravel::Result<Self> {
        let json = String::decode(row, index)?;
        let others = serde_json::from_str(&json).map_err(|error| {
            laravel::Error::msg(format!(
                "a price list's other prices are a JSON list of money, such as [{{\"amount\":4500,\"currency\":\"EUR\"}}]: {error}"
            ))
        })?;
        Ok(Self(others))
    }
}
