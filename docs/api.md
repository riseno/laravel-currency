# API reference

Every public item of `laravel-currency` 0.1, its settings, rules, command, table and errors. The
README shows them at work; `docs.rs` has each item's example.

- [Money](#money)
- [Currency](#currency)
- [Rounding](#rounding)
- [ExactMoney and Numeric](#exactmoney-and-numeric)
- [Prices](#prices)
- [Models and migrations](#models-and-migrations)
- [Formatting](#formatting)
- [Validation](#validation)
- [Exchange rates](#exchange-rates)
- [Rate providers](#rate-providers)
- [The visitor's currency](#the-visitors-currency)
- [Stripe](#stripe)
- [Service provider, settings and command](#service-provider-settings-and-command)
- [Errors](#errors)
- [Features](#features)

## Money

`Money { pub amount: i64, pub currency: Currency }`: `Copy`, `Eq`, `Hash`, `Serialize`,
`Deserialize`, `db::Embed`. `amount` is in minor units. It holds `-i64::MAX..=i64::MAX`.

| Item | Returns | Notes |
| --- | --- | --- |
| `Money::of(amount, currency)` | `Result<Money, Error>` | Major units: `"49.99"`, an integer, a `Decimal`. `TooPrecise` past the currency's decimals |
| `Money::of_minor(amount, currency)` | `Result<Money, Error>` | Minor units; `Overflow` for `i64::MIN` |
| `Money::zero(currency)` | `Result<Money, Error>` | |
| `add(other)`, `subtract(other)` | `Result<Money, Error>` | `CurrencyMismatch`, `Overflow` |
| `times(n: i64)` | `Result<Money, Error>` | Never rounds |
| `multiply(factor, Rounding)`, `divide(divisor, Rounding)` | `Result<Money, Error>` | `factor`/`divisor`: anything `Into<Numeric>` |
| `exact()` | `ExactMoney` | Several steps, rounded once |
| `allocate(&[u64])` | `Result<Vec<Money>, Error>` | Parts add up exactly; leftovers to the largest remainders (earlier on a tie), never to a zero ratio |
| `split(n)` | `Result<Vec<Money>, Error>` | `n` parts within one minor unit of each other, the larger first |
| `Money::sum(list)`, `Money::min(list)`, `Money::max(list)` | `Result<Money, Error>` | Any `IntoIterator` of `Money` or `&Money`; `Empty` for none |
| `abs()`, `negate()` | `Money` | |
| `is_zero()`, `is_positive()`, `is_negative()` | `bool` | |
| `compare(other)` | `Result<Ordering, Error>` | `CurrencyMismatch` |
| `greater_than`, `greater_than_or_equal`, `less_than`, `less_than_or_equal` | `Result<bool, Error>` | `CurrencyMismatch` |
| `==` | `bool` | Same amount and currency |
| `to_decimal()` | `Decimal` | Major units with the currency's decimals: `49.00` |
| `format()`, `format_locale(locale)` | `String` | [Formatting](#formatting) |
| `convert(currency, Rounding)` | `Convert`, awaited for `laravel::Result<Conversion>` | [Exchange rates](#exchange-rates) |
| `Display` | `49.00 USD`, `5000 JPY`, `-0.05 USD` | For logs and machines |
| JSON | `{"amount": 4900, "currency": "USD"}` | `amount` must be an integer in money's range; the code is read in any case |

There are no `+`, `-`, `*`, `<` operators and no `PartialOrd`, `From<f64>` or `Default`.

## Currency

`Currency`: `Copy`, `Eq`, `Ord`, `Hash`, displays, serializes and stores as its code.

| Item | Returns | Notes |
| --- | --- | --- |
| `Currency::of(code)` | `Result<Currency, Error>` | Any case; ISO 4217 (165 currencies with minor units, list one of 2026-09-17) or defined |
| `Currency::define(code, decimals)` | `Result<Currency, Error>` | 3 to 8 capitals or digits, not one of the ISO currencies above (ISO's codes without a minor unit, such as XAU, may be defined), at most 18 decimals; again with the same decimals returns it. A defined code a provider's feed lists (BTC, XAU) gets that provider's rates |
| `Currency::for_country(code)` | `Option<Currency>` | ISO 3166 alpha-2, from CLDR's region data |
| `code()`, `decimals()`, `name()`, `is_iso()` | | `name()` is ISO's English name, or the code of a defined currency |
| `IntoCurrency` | trait | `&str`, `String`, `&String`, `Currency`, `&Currency` |

## Rounding

`Up`, `Down`, `Ceiling`, `Floor`, `HalfUp`, `HalfDown`, `HalfCeiling`, `HalfFloor`, `HalfEven`,
`Unnecessary`.

| Mode | 2.5 | 1.5 | -1.5 | -2.5 | 1.2 | -1.2 |
| --- | --- | --- | --- | --- | --- | --- |
| `Up` | 3 | 2 | -2 | -3 | 2 | -2 |
| `Down` | 2 | 1 | -1 | -2 | 1 | -1 |
| `Ceiling` | 3 | 2 | -1 | -2 | 2 | -1 |
| `Floor` | 2 | 1 | -2 | -3 | 1 | -2 |
| `HalfUp` | 3 | 2 | -2 | -3 | 1 | -1 |
| `HalfDown` | 2 | 1 | -1 | -2 | 1 | -1 |
| `HalfCeiling` | 3 | 2 | -1 | -2 | 1 | -1 |
| `HalfFloor` | 2 | 1 | -2 | -3 | 1 | -1 |
| `HalfEven` | 2 | 2 | -2 | -2 | 1 | -1 |
| `Unnecessary` | error | error | error | error | error | error |

Ties are exact: a value a hair past a half is not a tie, at any length.

## ExactMoney and Numeric

`ExactMoney`: an exact fraction of a currency's minor unit (arbitrary-precision integers), never
rounded until `round`.

| Item | Returns | Notes |
| --- | --- | --- |
| `ExactMoney::of(amount, currency)` | `Result<ExactMoney, Error>` | Any number of decimals |
| `Money::exact()`, `From<Money>`, `From<&Money>` | `ExactMoney` | |
| `add(money)`, `subtract(money)` | `ExactMoney` | Money or exact money in the same currency |
| `multiply(factor)`, `divide(divisor)` | `ExactMoney` | |
| `round(Rounding)` | `Result<Money, Error>` | The chain's first mistake, `RoundingNecessary`, `Overflow` |
| `currency()` | `Currency` | |

The chain keeps every digit: a 100-digit factor adds about 100 to the fraction, and each step
costs more as it grows (100 such steps take about 0.1 s in a release build). Round between
steps when the factors come from a request.

`Numeric`: what `of`, `multiply` and `divide` take, from `i8`..`i128`, `u8`..`u128`, `isize`,
`usize`, `&str`, `String`, `&String`, `Decimal`, `&Decimal`. Text is plain decimal (sign, digits,
an optional point), at most 100 digits; anything else is `InvalidNumber`.

## Prices

`Prices`: a price list, one `Money` per currency, the first the base. `db::Json`: a model field
of this type is a JSON column, `[{"amount":4900,"currency":"USD"}, ...]`; an empty list doesn't
load.

| Item | Returns |
| --- | --- |
| `Prices::new(base)` | `Prices` |
| `set(price)` | `Prices`, replacing the price in that currency |
| `get(currency)` | `Option<Money>`, the set price only |
| `base()` | `Money` |
| `all()` | `&[Money]`, base first |
| `in_currency(currency, Rounding).await` | `laravel::Result<Money>`: the set price, else the base converted at the latest rate |

## Models and migrations

```rust,ignore
#[embed] pub price: Money,   // price_amount BIGINT, price_currency VARCHAR(8)
pub prices: Prices,          // a JSON column
```

| Item | What it is |
| --- | --- |
| `MoneyBlueprint` (in the prelude) | `table.money("price")` in a migration adds `price_amount` (`big_integer`) and `price_currency` (`string`, length 8) |
| `MoneyColumns<M>` | `Product::price`'s typed columns: `.amount`, `.currency`, and `.eq(&money)`, `.ne(&money)` on both |
| `Currency` as a column | Text; decoding fails with `UnknownCurrency` naming the code |
| `Money`, `Currency` in `#[laravel::input]` structs | Validated fields; rules see money as its JSON and a currency as its code |

`Option<Money>` fields aren't supported (`#[embed]` takes no `Option`).

## Formatting

| Item | Output |
| --- | --- |
| `money.format()` | In `CURRENCY_LOCALE` (`en` outside an application), from CLDR through ICU4X |
| `money.format_locale("de-DE")` | `de_DE` works too; a missing locale falls back as CLDR does; text that isn't a locale is `en` |
| `{{ money\|money }}`, `{{ money\|money("fr-FR") }}` | The MiniJinja filter (feature `minijinja`); takes a money value |

A currency CLDR doesn't know (a defined one) shows the locale's digits and its code: `1.250 PTS`.

## Validation

`use laravel_currency::rules;`

| Rule | Accepts |
| --- | --- |
| `rules::currency()` | A currency code, ISO or defined |
| `.only(["USD", "EUR"])` | Only these |
| `rules::amount()` | Text or a number in major units, in the currency of the sibling field `currency`; or a money object `{"amount": 4999, "currency": "USD"}`, in that currency when the field (or `.currency(..)`) names one |
| `.currency_field("price_currency")` | The currency from another field |
| `.currency("USD")` | This currency, whatever the input says; a code that isn't a currency fails every value with `UnknownCurrency` |
| `.min("0.50")`, `.max("10000")` | Limits in major units, inclusive |
| `.positive()` | Above zero |

| Message |
| --- |
| The :attribute field must be a currency code, such as USD. |
| The :attribute field must be one of these currencies: USD, EUR. |
| The :attribute field must be an amount, such as 49.99. |
| The :attribute field must be money, such as {"amount": 4999, "currency": "USD"}. |
| The :attribute field must have at most 2 decimals in USD. |
| The :attribute field must be more than zero. |
| The :attribute field must be in :currency. |
| The :attribute field must be at least :min. / at most :max. |

Missing and blank fields pass (add `required`). An amount whose currency field is missing or
unknown passes the amount rule; the currency field's own rule reports it. A field typed
`Decimal` refuses text that isn't a number with the framework's message before the rule runs.

## Exchange rates

`ExchangeRate { base, quote, value: Decimal, provider: String, date: Date }`: one `base` buys
`value` of `quote`, as `provider` published it for `date` (`provider` is `none` between a
currency and itself).

| Item | Returns |
| --- | --- |
| `ExchangeRate::find(base, quote)` | `FindRate`; `.on(date)`; awaited for `laravel::Result<ExchangeRate>` |
| `ExchangeRate::refresh()` | `Refresh`; `.on(date)`, `.provider(name)`; awaited for `laravel::Result<Vec<Refreshed>>` |
| `Refreshed { provider, date, rates }` | What one provider's refresh stored |
| `money.convert(currency, Rounding)` | `Convert`; `.on(date)`; awaited for `laravel::Result<Conversion>` |
| `Conversion { money, rate }` | The converted money and the rate used |

- **Lookup:** providers in order; for each, its last stored date on or before the date, at most
  `CURRENCY_MAX_RATE_AGE` days before; in that date's rates, the published rate, else the inverse
  of one, else a cross rate through a currency both are quoted against. Worked-out rates keep 15
  significant digits, and conversions multiply by exactly the `value` they return. Only rates
  the table holds count (above zero at 12 decimals, below 10^18), so a row written by hand can't
  make a price free.
- **Refresh:** every provider is fetched; a provider's failure is logged and returned after the
  others are stored. A table dated after the date asked for, or after tomorrow for the latest,
  is the provider's failure. A provider's table is one upsert keyed by
  `(provider, date, base, quote)`, in key order, in `transaction_with_attempts(5)`; a rate the
  table can't hold as it is (not above zero at 12 decimals, or 10^18 and more) is left out and
  logged.
- **Table** `currency_exchange_rates`: `id`, `provider` (64), `date`, `base` (8), `quote` (8),
  `rate` `decimal(30, 12)`, `created_at`, `updated_at`, unique `(provider, date, base, quote)`.
  Migration `0001_01_02_000001_create_currency_exchange_rates_table`.
- **Cache:** key `laravel-currency:rates:{provider}:{date}`, the provider's rates for the date a
  lookup on `date` uses, for `CURRENCY_CACHE_TTL` seconds; never a miss. A refresh forgets the
  keys of the dates it could change, in its own cache store.

## Rate providers

| Provider | Name | Base | Needs | Notes |
| --- | --- | --- | --- | --- |
| `Ecb::new()` | `ecb` | EUR | nothing | ~30 currencies, working days; daily file, 90-day file, or the history since 1999 for a past date |
| `OpenExchangeRates::new(app_id)` | `open_exchange_rates` | USD | `OPEN_EXCHANGE_RATES_APP_ID` | `latest.json`, `historical/{date}.json` |
| `Fixer::new(access_key)` | `fixer` | EUR | `FIXER_ACCESS_KEY` | `.url(..)` / `FIXER_URL`; the free plan is `http://` only, which sends the key in the clear and lets the rates be changed on the way, so an `http://` `FIXER_URL` needs `FIXER_ALLOW_HTTP=true` |
| `FakeProvider::new()`, `FakeProvider::named(name)` | `fake` | any | | `.rates(date, base, [(quote, rate)])`, `fail(message)`, `succeed()`, `fetches()`; clones share state |

`RateProvider` (implement with `#[laravel_currency::async_trait]`): `fn name(&self) -> &str`,
`async fn fetch(&self, date: Option<Date>) -> laravel::Result<RateTable>`.
`RateTable { date, base, rates: BTreeMap<Currency, Decimal> }`: `RateTable::new(date, base)`,
`.rate(quote, "1.0855")`, which refuses a rate the table can't hold (not above zero at 12
decimals, or 10^18 and more). Codes a feed lists that aren't currencies here (BTC, XAU) are
skipped, and so are rates the table can't hold.

## The visitor's currency

`VisitorCurrency(pub Currency)`, a handler argument that never rejects: the first currency in
`CURRENCY_SUPPORTED` (any when empty) of `?currency=` (kept in the session under `currency`
when the route has one), the session's `currency`, `CF-IPCountry`, `Accept-Language` (by
weight; each language's region, or its likely region), then `CURRENCY_DEFAULT`, or the first
supported currency when the default isn't one.

## Stripe

Feature `stripe`.

| Item | Returns |
| --- | --- |
| `money.to_stripe_amount()` | `Result<i64, Error>`; `Error::Stripe` for an amount Stripe can't charge as it is, or a defined currency |
| `Money::from_stripe(amount, currency)` | `Result<Money, Error>` |
| `money.stripe_currency()` | `String`, lowercase |
| `money.for_stripe(Rounding)` | `Result<Money, Error>`, rounded to an amount Stripe charges |
| `money.allocate_for_stripe(&[u64])`, `money.split_for_stripe(n)` | `Result<Vec<Money>, Error>`, each part one Stripe charges, adding up exactly |

| Currencies | Stripe's `amount` | Step |
| --- | --- | --- |
| BIF CLP DJF GNF JPY KMF KRW MGA PYG RWF VND VUV XAF XOF XPF | whole units (MGA is two decimals in ISO 4217) | 1 |
| ISK, UGX | hundredths, always `00` | 1 unit |
| BHD JOD KWD OMR TND | thousandths, ending in `0` | 0.010 |
| every other | hundredths (IQD and LYD have three decimals in ISO 4217, CLF and UYW four) | 0.01 |

## Service provider, settings and command

`CurrencyServiceProvider::new()`, `.provider(impl RateProvider)` (given providers replace
`CURRENCY_PROVIDERS`, in order). It registers the migration, the providers, `currency:refresh`
daily at 17:00 on every scheduler, and the `money` filter. Booting fails for a provider named
without its key, a `CURRENCY_MAX_RATE_AGE` outside 0 to 3650, and an `http://` `FIXER_URL`
without `FIXER_ALLOW_HTTP=true`.

| Variable | Default | `CurrencyConfig` field |
| --- | --- | --- |
| `CURRENCY_DEFAULT` | `USD` | `default` |
| `CURRENCY_SUPPORTED` | (any) | `supported` |
| `CURRENCY_LOCALE` | `en` | `locale` |
| `CURRENCY_PROVIDERS` | `ecb` | `providers` |
| `CURRENCY_MAX_RATE_AGE` | `7` (days, 0 to 3650) | `max_rate_age` |
| `CURRENCY_CACHE_TTL` | `3600` (seconds) | `cache_ttl` |
| `OPEN_EXCHANGE_RATES_APP_ID` | | `open_exchange_rates_app_id` |
| `FIXER_ACCESS_KEY` | | `fixer_access_key` |
| `FIXER_URL` | `https://data.fixer.io/api` | `fixer_url` |
| `FIXER_ALLOW_HTTP` | `false` | `fixer_allow_http` |

`currency:refresh [--date=YYYY-MM-DD] [--provider=NAME]` (`RefreshCommand`): prints
`ecb: stored 29 rates for 2026-12-10.` per provider; exits 1 when one failed.

## Errors

`laravel_currency::Error`, `#[non_exhaustive]`, `Clone`, `Eq`. `Error::from_laravel(&error)`
gets it back from a `laravel::Error`.

| Variant | Status | When |
| --- | --- | --- |
| `UnknownCurrency { code }` | 422 | A code that isn't a currency |
| `InvalidCurrencyCode { code }` | 500 | `Currency::define` with a code that can't be one |
| `CurrencyConflict { code, decimals }` | 500 | Defined again with other decimals |
| `InvalidNumber { text }` | 422 | Text that isn't a plain decimal |
| `TooPrecise { amount, currency, decimals }` | 422 | More decimals than the currency's |
| `CurrencyMismatch { expected, found }` | 500 | Two currencies met |
| `Overflow` | 422 | Past `i64` minor units |
| `DivisionByZero` | 500 | |
| `RoundingNecessary { amount, currency }` | 500 | `Rounding::Unnecessary` met a fraction |
| `InvalidRatios { ratios }` | 500 | No ratio above zero, or zero parts |
| `Empty { operation }` | 500 | `sum`, `min`, `max` of nothing |
| `NoRate { base, quote, date, max_age }` | 503 | No stored rate |
| `Provider { provider, message }` | 502 | A provider failed, or isn't configured |
| `Stripe { money, reason }` | 500 | Stripe can't take the amount as it is |

## Features

| Feature | Default | Adds |
| --- | --- | --- |
| `minijinja` | no | The `money` filter |
| `stripe` | no | Stripe's amounts |

`prelude`: `Currency`, `CurrencyServiceProvider`, `Error`, `ExactMoney`, `ExchangeRate`, `Money`,
`MoneyBlueprint`, `Prices`, `Rounding`, `VisitorCurrency`, `rules`.
