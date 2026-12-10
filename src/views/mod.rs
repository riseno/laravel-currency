//! The `money` filter for MiniJinja views (the `minijinja` feature).

use laravel::view::minijinja::{Environment, Error, ErrorKind, Value};
use serde::Deserialize;

use crate::Money;

/// Adds `{{ price|money }}` (the application's locale) and `{{ price|money("de-DE") }}`. `none`,
/// as an `Option<Money>` that has none, shows nothing.
pub(crate) fn register(environment: &mut Environment<'static>) {
    environment.add_filter("money", |money: Value, locale: Option<String>| {
        if money.is_none() || money.is_undefined() {
            return Ok(String::new());
        }
        let money = Money::deserialize(money).map_err(|error| {
            Error::new(
                ErrorKind::InvalidOperation,
                format!(
                    "the money filter takes money, such as {{\"amount\": 4900, \"currency\": \"USD\"}}: {error}"
                ),
            )
        })?;
        Ok::<_, Error>(match locale {
            Some(locale) => money.format_locale(&locale),
            None => money.format(),
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_filter_formats_money_and_refuses_anything_else() {
        let mut environment = Environment::new();
        register(&mut environment);
        let price = serde_json::json!({ "amount": 500000, "currency": "JPY" });
        let render = |template: &str| {
            environment.render_str(template, serde_json::json!({ "price": price }))
        };
        assert_eq!(render("{{ price|money }}").unwrap(), "¥500,000");
        assert_eq!(render("{{ price|money('ja-JP') }}").unwrap(), "￥500,000");
        let error = render("{{ 5|money }}").unwrap_err();
        assert!(
            error.to_string().contains("the money filter takes money"),
            "{error}"
        );
        // Optional money in a view: nothing shows for none, and errors keep to what was given.
        assert_eq!(render("[{{ none|money }}]").unwrap(), "[]");
        assert_eq!(render("[{{ missing|money }}]").unwrap(), "[]");
        let error = render("{{ {'amount': 1}|money }}").unwrap_err().to_string();
        assert!(!error.contains("Unchecked"), "{error}");
    }
}
