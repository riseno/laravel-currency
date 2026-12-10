use std::convert::Infallible;

use icu_locale::{LanguageIdentifier, LocaleExpander};
use laravel::axum::extract::FromRequestParts;
use laravel::axum::http::request::Parts;
use laravel::session::Session;

use crate::{Currency, CurrencyConfig};

/// The session key the visitor's choice is kept under.
const SESSION_KEY: &str = "currency";

/// A handler argument: the currency to show this visitor prices in.
///
/// It's the first of these that's a currency the application supports (`CURRENCY_SUPPORTED`,
/// any when empty):
///
/// 1. `?currency=EUR` in the URL, the visitor's override, which a session keeps for later pages;
/// 2. the choice kept in the session;
/// 3. the `CF-IPCountry` header Cloudflare adds, by the country's currency;
/// 4. the `Accept-Language` header, by the region of each language the browser asks for, or the
///    language's likely region (`de` is Germany's);
/// 5. `CURRENCY_DEFAULT`, or the first supported currency when the default isn't one.
///
/// The headers only pick a currency to show; anyone can send them, so never charge by them
/// without the visitor seeing the price first.
///
/// ```no_run
/// use laravel_currency::{Prices, Rounding, VisitorCurrency};
///
/// pub async fn show(VisitorCurrency(currency): VisitorCurrency) -> laravel::Result<String> {
///     # let prices: Prices = todo!();
///     let price = prices.in_currency(currency, Rounding::Up).await?;
///     Ok(price.format())
/// }
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VisitorCurrency(pub Currency);

impl<S: Send + Sync> FromRequestParts<S> for VisitorCurrency {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Infallible> {
        Ok(Self(detect(parts)))
    }
}

fn detect(parts: &Parts) -> Currency {
    let config = laravel::config();
    let config = config.section::<CurrencyConfig>();
    let supported = |currency: Currency| {
        config.supported.is_empty()
            || config
                .supported
                .iter()
                .any(|code| code.trim().eq_ignore_ascii_case(currency.code()))
    };
    let pick = |code: &str| {
        Currency::of(code)
            .ok()
            .filter(|&currency| supported(currency))
    };
    let session = parts.extensions.get::<Session>();

    let chosen = parts.uri.query().and_then(|query| {
        query
            .split('&')
            .find_map(|pair| pair.strip_prefix("currency="))
            .and_then(pick)
    });
    if let Some(currency) = chosen {
        if let Some(session) = session {
            session.put(SESSION_KEY, currency.code());
        }
        return currency;
    }
    let header = |name: &str| {
        parts
            .headers
            .get(name)
            .and_then(|value| value.to_str().ok())
    };
    session
        .and_then(|session| session.get::<String>(SESSION_KEY))
        .and_then(|code| pick(&code))
        .or_else(|| {
            header("cf-ipcountry")
                .and_then(Currency::for_country)
                .filter(|&currency| supported(currency))
        })
        .or_else(|| {
            header("accept-language")
                .into_iter()
                .flat_map(languages)
                .filter_map(|language| Currency::for_country(&region(&language)?))
                .find(|&currency| supported(currency))
        })
        .or_else(|| pick(&config.default))
        .or_else(|| config.supported.iter().find_map(|code| pick(code)))
        .unwrap_or_else(|| Currency::of("USD").expect("USD is a currency"))
}

/// The languages in an `Accept-Language` header, most wanted first.
fn languages(header: &str) -> Vec<String> {
    let mut languages: Vec<(String, u16)> = header
        .split(',')
        .take(16)
        .filter_map(|part| {
            let mut pieces = part.split(';');
            let tag = pieces.next()?.trim();
            let weight = pieces
                .find_map(|piece| piece.trim().strip_prefix("q="))
                .and_then(|q| q.parse::<f32>().ok())
                .map_or(1000, |q| (q.clamp(0.0, 1.0) * 1000.0) as u16);
            (!tag.is_empty() && tag != "*" && weight > 0).then(|| (tag.to_owned(), weight))
        })
        .collect();
    // Stable, so languages of one weight keep the browser's order.
    languages.sort_by_key(|language| std::cmp::Reverse(language.1));
    languages.into_iter().map(|(tag, _)| tag).collect()
}

/// A language's region, or its likely one: `de-CH` is CH, `ja` is JP.
fn region(language: &str) -> Option<String> {
    let mut id: LanguageIdentifier = language.replace('_', "-").parse().ok()?;
    if id.region.is_none() {
        LocaleExpander::new_common().maximize(&mut id);
    }
    id.region.map(|region| region.as_str().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_come_most_wanted_first() {
        assert_eq!(
            languages("en;q=0.5, de-CH, fr;q=0.9, *;q=0.1, xx;q=0"),
            ["de-CH", "fr", "en"]
        );
    }

    #[test]
    fn a_bare_language_has_its_likely_region() {
        assert_eq!(region("de-CH").as_deref(), Some("CH"));
        assert_eq!(region("ja").as_deref(), Some("JP"));
        assert_eq!(region("pt_BR").as_deref(), Some("BR"));
        assert_eq!(region("!!"), None);
    }
}
