//! Validation rules for currencies and amounts, and `Money` and `Currency` as validated fields.
//!
//! ```
//! use laravel_currency::rules;
//!
//! #[laravel::input]
//! pub struct StoreProduct {
//!     #[validate(required, rules::currency().only(["USD", "EUR"]))]
//!     pub currency: String,
//!     #[validate(required, rules::amount().min("0.01"))]
//!     pub price: String,
//! }
//! ```

use laravel::validation::__private::{Decoded, Project, ProjectContext, project_json};
use laravel::validation::{Field, InputValue, Message, RuleError, ValidationRule};

use crate::money::ratio::Ratio;
use crate::{Currency, Money};

/// The field is a currency code: ISO 4217's or one the application defined.
///
/// ```
/// use laravel_currency::rules;
///
/// #[laravel::input]
/// pub struct Checkout {
///     #[validate(required, rules::currency())]
///     pub currency: String,
/// }
/// ```
#[must_use]
pub fn currency() -> CurrencyRule {
    CurrencyRule { only: Vec::new() }
}

/// The field is an amount of money: text or a number in major units (`49.99`) in the currency
/// of the sibling field `currency`, or a money object (`{"amount": 4999, "currency": "USD"}`).
///
/// ```
/// use laravel_currency::rules;
///
/// #[laravel::input]
/// pub struct StoreProduct {
///     #[validate(required, rules::currency())]
///     pub currency: String,
///     #[validate(required, rules::amount().positive().max("10000"))]
///     pub price: String,
/// }
/// ```
#[must_use]
pub fn amount() -> AmountRule {
    AmountRule {
        currency: Source::Field("currency".to_owned()),
        min: None,
        max: None,
        positive: false,
    }
}

/// The rule [`currency()`] makes.
#[derive(Clone, Debug)]
pub struct CurrencyRule {
    only: Vec<String>,
}

impl CurrencyRule {
    /// Accepts only these currencies.
    ///
    /// ```
    /// let rule = laravel_currency::rules::currency().only(["USD", "EUR"]);
    /// ```
    #[must_use]
    pub fn only<'a>(mut self, codes: impl IntoIterator<Item = &'a str>) -> Self {
        self.only = codes.into_iter().map(str::to_ascii_uppercase).collect();
        self
    }
}

impl ValidationRule for CurrencyRule {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let Some(currency) = field
            .value
            .and_then(InputValue::as_str)
            .and_then(|code| Currency::of(code).ok())
        else {
            return Err(field.reject("The :attribute field must be a currency code, such as USD."));
        };
        if !self.only.is_empty() && !self.only.iter().any(|code| code == currency.code()) {
            return Err(field.reject(
                Message::new("The :attribute field must be one of these currencies: :currencies.")
                    .with("currencies", self.only.join(", ")),
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
enum Source {
    Field(String),
    Fixed(String),
}

/// The rule [`amount()`] makes.
#[derive(Clone, Debug)]
pub struct AmountRule {
    currency: Source,
    min: Option<String>,
    max: Option<String>,
    positive: bool,
}

impl AmountRule {
    /// Reads the currency from another field than `currency`.
    ///
    /// ```
    /// let rule = laravel_currency::rules::amount().currency_field("price_currency");
    /// ```
    #[must_use]
    pub fn currency_field(mut self, field: &str) -> Self {
        self.currency = Source::Field(field.to_owned());
        self
    }

    /// Checks the amount in this currency, whatever the input says.
    ///
    /// ```
    /// let rule = laravel_currency::rules::amount().currency("JPY");
    /// ```
    #[must_use]
    pub fn currency(mut self, code: &str) -> Self {
        self.currency = Source::Fixed(code.to_owned());
        self
    }

    /// The amount is at least `min`, in major units, such as `"0.50"`.
    ///
    /// ```
    /// let rule = laravel_currency::rules::amount().min("0.50");
    /// ```
    #[must_use]
    pub fn min(mut self, min: &str) -> Self {
        self.min = Some(min.to_owned());
        self
    }

    /// The amount is at most `max`, in major units.
    ///
    /// ```
    /// let rule = laravel_currency::rules::amount().max("10000");
    /// ```
    #[must_use]
    pub fn max(mut self, max: &str) -> Self {
        self.max = Some(max.to_owned());
        self
    }

    /// The amount is above zero.
    ///
    /// ```
    /// let rule = laravel_currency::rules::amount().positive();
    /// ```
    #[must_use]
    pub fn positive(mut self) -> Self {
        self.positive = true;
        self
    }

    /// The amount in major units and its currency, or the field's rejection.
    fn read(&self, field: &Field<'_>) -> Result<Option<(Ratio, Currency)>, RuleError> {
        const INVALID: &str = "The :attribute field must be an amount, such as 49.99.";
        let Some(value) = field.value else {
            return Ok(None);
        };
        // A currency the rule names but that isn't one would check nothing, so it fails instead.
        let named = match &self.currency {
            Source::Fixed(code) => Some(Currency::of(code)?),
            Source::Field(name) => field
                .get(name)
                .and_then(InputValue::as_str)
                .and_then(|code| Currency::of(code).ok()),
        };
        if value.is_object() {
            // A money object: minor units and a currency, which must be the one the rule names.
            let money = value
                .get("amount")
                .and_then(InputValue::as_number)
                .and_then(|amount| amount.as_i64())
                .zip(value.get("currency").and_then(InputValue::as_str))
                .and_then(|(amount, code)| Money::of_minor(amount, code).ok())
                .ok_or_else(|| field.reject("The :attribute field must be money, such as {\"amount\": 4999, \"currency\": \"USD\"}."))?;
            if let Some(named) = named
                && named != money.currency
            {
                return Err(field.reject(
                    Message::new("The :attribute field must be in :currency.")
                        .with("currency", named.code()),
                ));
            }
            return Ok(Some((
                money.ratio().scale(-i32::from(money.currency.decimals())),
                money.currency,
            )));
        }
        let text = match value {
            InputValue::String(text) => text.as_str(),
            InputValue::Number(number) => number.as_str(),
            _ => return Err(field.reject(INVALID)),
        };
        let major = Ratio::parse(text).ok_or_else(|| field.reject(INVALID))?;
        // Without a currency, the currency field's own rules say what's wrong.
        Ok(named.map(|currency| (major, currency)))
    }
}

impl ValidationRule for AmountRule {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let Some((major, currency)) = self.read(field)? else {
            return Ok(());
        };
        let decimals = currency.decimals();
        if major
            .scale(i32::from(decimals))
            .round(crate::Rounding::Unnecessary)
            .is_none()
        {
            return Err(field.reject(
                Message::new(
                    "The :attribute field must have at most :decimals decimals in :currency.",
                )
                .with("decimals", decimals.to_string())
                .with("currency", currency.code()),
            ));
        }
        if self.positive && (major.is_zero() || major.is_negative()) {
            return Err(field.reject("The :attribute field must be more than zero."));
        }
        let limit = |text: &Option<String>| -> Result<Option<Ratio>, RuleError> {
            text.as_deref()
                .map(|text| {
                    Ratio::parse(text).ok_or_else(|| {
                        RuleError::from(laravel::Error::from(crate::Error::InvalidNumber {
                            text: text.to_owned(),
                        }))
                    })
                })
                .transpose()
        };
        if let Some(min) = limit(&self.min)?
            && major.sub(&min).is_negative()
        {
            return Err(field.reject(
                Message::new("The :attribute field must be at least :min.")
                    .with("min", self.min.clone().unwrap_or_default()),
            ));
        }
        if let Some(max) = limit(&self.max)?
            && max.sub(&major).is_negative()
        {
            return Err(field.reject(
                Message::new("The :attribute field must be at most :max.")
                    .with("max", self.max.clone().unwrap_or_default()),
            ));
        }
        Ok(())
    }
}

// `Money` and `Currency` fields of a validated struct: rules see a currency as its code and money
// as the JSON it serializes to.

impl Project for Currency {
    fn project<'a>(&'a self, _: Option<&'a InputValue>, _: &ProjectContext) -> Decoded<'a> {
        Decoded::String(self.code().to_owned())
    }
}

impl Project for Money {
    fn project<'a>(&'a self, _: Option<&'a InputValue>, _: &ProjectContext) -> Decoded<'a> {
        project_json(self)
    }
}
