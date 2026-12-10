# Changelog

## Unreleased

The first version: currencies, money and exchange rates for Laravel Rust.

- `Money`: integer minor units and a `Currency`, exact operations that refuse a currency mismatch,
  multiply and divide with brick/money's ten rounding modes, `allocate` and `split` without a lost
  cent, `sum`, `min`, `max`, and `ExactMoney` for rounding once at the end.
- ISO 4217 currencies with their minor units, and currencies an application defines.
- `#[embed]` model columns (`table.money("price")`), JSON `{"amount": 4900, "currency": "USD"}`,
  `Prices` price lists, validation rules, CLDR formatting through ICU4X, and a MiniJinja filter.
- Exchange rates from the ECB, Open Exchange Rates, Fixer or a fake, stored in
  `currency_exchange_rates`, refreshed by `currency:refresh` on every server at once, historical
  by date, cached, and conversions that return the rate, provider and date they used.
- `VisitorCurrency`, from `?currency=`, the session, `CF-IPCountry` or `Accept-Language`.
- The `stripe` feature: Stripe's amounts, with its zero-decimal currencies, ISK and UGX, and its
  three-decimal currencies.
