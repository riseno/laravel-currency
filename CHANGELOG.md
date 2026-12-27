# Changelog

## 0.4.0

Released on 2026-12-27.

- Support for `laravel-rust` 0.7.0, which this version requires (`=0.7.0`). Use 0.3.0 with `laravel-rust` 0.5.
- Nothing in the package's code or API changed: 0.6.0 and 0.7.0 forced no change here.

## 0.3.0

Released on 2026-12-23.

- Support for `laravel-rust` 0.5.0, which this version requires (`=0.5.0`). Use 0.2.0 with `laravel-rust` 0.4.
- Nothing in the package's code or API changed: 0.5.0 forced no change here. The one write outside a transaction that could run twice after a dropped connection doesn't exist: the rates are stored by an upsert inside a transaction, so a repeat changes nothing.
- The tests no longer need `RUST_MIN_STACK=4194304`: 0.5.0 keeps `schedule:run`'s futures off the stack, so `.cargo/config.toml` is gone and the suite passes on a 2 MB test thread on SQLite, PostgreSQL and MySQL.

## 0.2.0

Released on 2026-12-19.

- Support for `laravel-rust` 0.4.0, which this version requires (`=0.4.0`). Use 0.1.1 with `laravel-rust` 0.3.
- Forced by 0.4.0: `Decoded::String` takes a `Box<str>`, so the money validation rule's projection converts with `.into()`. `Decimal::round` now rounds halves away from zero, so the check that refuses a rate the table would keep as zero compares against half of the last stored decimal instead; a rate of exactly 5e-13 is still refused, as before.
- The tests run with `RUST_MIN_STACK=4194304` (`.cargo/config.toml`, not in the package): in a debug build `schedule:run` uses about twice the stack on `laravel-rust` 0.4.0 and overflowed a 2 MB test thread on PostgreSQL and MySQL. Nothing in the package changes.
- No change to the package's own API.

## 0.1.1

Released on 2026-12-14.

- The money validation rule reads input through `InputValue`'s accessor methods instead of matching its variants, so it builds on `laravel-rust` 0.3.0 and on the 0.x branch, where `InputValue` is opaque. It validates exactly as before.

## 0.1.0

Released 2026-12-10.

- First release, for `laravel-rust` 0.3.0: `Money`, an exact amount in integer minor units of an ISO 4217 currency or one the application defines, with operations that refuse to mix currencies, brick/money's ten rounding modes, `allocate` and `split` that never lose a cent, and `ExactMoney` for rounding once at the end. A float where money takes a number doesn't compile.
- Money in models (`#[embed]`, `table.money(..)`), in JSON as `{"amount": 4900, "currency": "USD"}`, in price lists (`Prices`, a price per currency with the rest converted), in validation rules, formatted for any locale from CLDR through ICU4X, and in MiniJinja views (feature `minijinja`).
- Exchange rates from the ECB, Open Exchange Rates or Fixer, stored by `currency:refresh` daily on one server and safe on many at once, historical by date and cached; conversions return the rate, provider and date they used. `ExchangeRate::fake(&app)` fakes them in tests. Tested on SQLite, PostgreSQL 16 and MySQL 8.4.
- The visitor's currency (`VisitorCurrency`) from `?currency=`, the session, `CF-IPCountry` or `Accept-Language`, and Stripe's amounts for its zero-decimal, ISK/UGX and three-decimal currencies (feature `stripe`).
