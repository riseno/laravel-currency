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
  `currency_exchange_rates`, refreshed by `currency:refresh`, historical by date, cached, and
  conversions that return the rate, provider and date they used.
- `VisitorCurrency`, from `?currency=`, the session, `CF-IPCountry` or `Accept-Language`.
- The `stripe` feature: Stripe's amounts, with its zero-decimal currencies, ISK and UGX, and its
  three-decimal currencies.
- Refusals that keep prices right: rates the table can't hold (zero, say) are left out and never
  used, a provider's table dated ahead of today is its failure, a money object in another
  currency than `rules::amount()` names is invalid, money never holds `i64::MIN`, and Fixer over
  `http://` needs `FIXER_ALLOW_HTTP=true`. API keys stay out of `Debug` output.
- `currency:refresh` runs daily at 17:00 UTC, or as `CURRENCY_REFRESH` says (`hourly`, a cron
  expression), on one server (`on_one_runner`); a run on several stays safe, as each date's rates
  are one upsert.
- Tests: `ExchangeRate::fake(&app)` swaps the application's rate providers for a `FakeProvider`,
  and `FakeProvider::store()` stores its rates without a refresh or the clock.
- `Prices` is an `#[embed]` field: the base in `<field>_amount` and `<field>_currency`, with
  typed filters, the other prices as JSON in `<field>_others` (`table.prices("price")`). It's no
  longer a JSON column, and `all()` returns a `Vec<Money>`.
- `VisitorCurrency::of(&request)`, and `rules::amount().currency_of_visitor()`, which a middleware
  the provider adds to the `web` and `api` groups makes work.
- Rates are stored as text, to 12 decimals, so SQLite keeps every digit as PostgreSQL and MySQL do.
- Formatting never rounds an amount to CLDR's decimals (HUF 1.50 showed as HUF 2), shows a
  defined currency in the locale's pattern, and no longer prints ICU4X's missing-symbol line.
- Settings errors are `Error::Config`, naming the setting; a `CURRENCY_DEFAULT` or
  `CURRENCY_SUPPORTED` code that isn't a currency, or a `CURRENCY_LOCALE` that isn't a locale,
  stops the application starting.
- Messages: `NoRate` names the providers asked (and reads right for `CURRENCY_MAX_RATE_AGE=0`),
  `--provider` lists the application's, limits show as money (`at most $10,000.00`), Stripe's
  step and refused amounts are in their own units, and money's JSON errors say `Money`.
- A float where money takes a number is a compile error that says to pass decimal text
  (`IntoNumeric` replaces `Into<Numeric>`); `{{ none|money }}` shows nothing.
