# API sketch

Drafted before the code, to fix the shape of the public API, and kept for the reasoning.
`docs/api.md` is the reference.

## The whole package in one screen

```rust
use laravel_currency::prelude::*;

// Money: exact, integer minor units, one currency, never a float.
let price = Money::of("49.00", "USD")?;            // from text, integers or a Decimal
let cents = Money::of_minor(4900, "USD")?;         // from minor units, as Stripe counts them
assert_eq!(price, cents);
assert_eq!(price.amount, 4900);

let total = price.times(3)?.add(Money::of("4.95", "USD")?)?;   // Err(CurrencyMismatch) for EUR
let tax = total.multiply("0.0825", Rounding::HalfUp)?;           // rounding is always named
let shares = Money::of("100", "USD")?.split(3)?;                // [33.34, 33.33, 33.33], no lost cent
let parts = total.allocate(&[70, 30])?;                          // largest remainders get the cents
let net = total.exact().multiply("0.9").divide(3).round(Rounding::HalfEven)?; // round once
Money::sum(&prices)?; Money::min(&prices)?; Money::max(&prices)?;

price.format();                  // "$49.00", the app's locale (CURRENCY_LOCALE)
price.format_locale("de-DE");    // "49,00 $"
price.to_string();               // "49.00 USD", for logs and machines

// Storing and showing it.
#[model]
pub struct Product {
    pub id: i64,
    #[embed]
    pub price: Money,            // price_amount BIGINT, price_currency VARCHAR
    pub prices: Prices,          // a JSON list of Money, one per currency
}
// migration: table.money("price"); table.json("prices");
// JSON: "price": { "amount": 4900, "currency": "USD" }
// MiniJinja: {{ product.price|money }}, {{ product.price|money("fr-FR") }}

// Exchange rates: stored in `exchange_rates`, refreshed by `currency:refresh` on every server.
let eur = price.convert("EUR", Rounding::HalfEven).await?;       // Conversion { money, rate }
let eur = price.convert("EUR", Rounding::HalfEven).on(date).await?; // historical
eur.rate.value; eur.rate.provider; eur.rate.date;                // provenance
let rate = ExchangeRate::find("USD", "EUR").await?;              // Err(NoRate) says what to run

// Price lists, and the visitor's currency.
let price = product.prices.in_currency(visitor, Rounding::Up).await?; // set price, else converted
pub async fn show(VisitorCurrency(visitor): VisitorCurrency) { /* ?currency=, session, CF-IPCountry, Accept-Language */ }

// Stripe (feature "stripe").
price.to_stripe_amount()?; Money::from_stripe(500, "isk")?;      // ISK and UGX in hundredths
```

## Concepts, and only these

| Concept | What it is |
| --- | --- |
| `Money` | An amount in a currency's minor units (`amount: i64`) and its `Currency`. `Copy`. |
| `Currency` | An ISO 4217 currency, or one the app defines (`Currency::define("PTS", 0)`). `Copy`. |
| `Rounding` | The ten rounding modes brick/money has. Every operation that can round takes one. |
| `ExactMoney` | An unrounded intermediate result (an exact fraction), rounded once with `.round(mode)`. |
| `Prices` | A price list: one `Money` per currency, the first being the base for conversions. |
| `ExchangeRate` | A rate with its provenance: base, quote, value, provider, date. |
| `RateProvider` | Where rates come from: `Ecb`, `OpenExchangeRates`, `Fixer`, `FakeProvider`, or your own. |
| `VisitorCurrency` | A handler argument: the currency to show the visitor. |
| `Error` | Every refusal, each saying what to do next. |

## Names, and why

- **`add`, `subtract`, `multiply`, `divide`, `allocate`, `split`, `sum`, `min`, `max`, `abs`,
  `negate`, `is_zero`, `is_positive`, `is_negative`, `greater_than`, `less_than`**: moneyphp's
  vocabulary (117M installs, and what cknow/laravel-money and akaunting/laravel-money expose to
  Laravel developers), in snake case. brick/money's `plus`/`minus` are rarer in Laravel code.
- **`times(n)`** multiplies by a whole number, which never rounds, so it takes no `Rounding`.
  `multiply(factor, rounding)` is for fractions. Both exist because the common case (a quantity)
  should be one short call, as in laravel-ticketing.
- **`of` / `of_minor`**: brick/money's constructors. `of_minor` says "minor units" at the call
  site, so `Money::of_minor(930, "USD")` can't be read as 930 dollars.
- **`amount` is the minor-unit integer**, as Stripe, moneyphp and laravel-ticketing call it. The
  column is `<field>_amount`, the JSON key is `amount`: one number everywhere.
- **`exact()` / `ExactMoney`**: brick/money's `RationalMoney`, named for what it gives you.
  Errors inside the chain (a bad factor, dividing by zero, another currency) surface at
  `round(..)`, so the chain needs one `?`.
- **`format()` / `format_locale(..)`**: akaunting's `format`/`formatLocale`.
- **`convert(currency, rounding)`**, awaited, with `.on(date)` for a past rate: Laravel Rust's
  awaited builders. Swap's `latest`/`historical` became one call with an optional date.
- **`ExchangeRate::find`**: "find" is Laravel's word for a lookup that may come back empty; here
  an empty lookup is `Error::NoRate`, whose message names `currency:refresh`.
- **`currency:refresh`**: the command, as Laravel names commands `group:verb`.
- **`rules::currency()` and `rules::amount()`**: Laravel's rules are lowercase words
  (`'currency' => ['required', ...]`).

## Not in the API, on purpose

- **No `+`, `-`, `<` operators or `PartialOrd`.** An operator can't return the currency-mismatch
  error, and a panic in billing code is worse than a `?`.
- **No floats.** `Numeric` (what `of`, `multiply` and `divide` take) is made from integers,
  decimal text and `Decimal`, never `f64`.
- **No per-currency constructors** (`Money::usd(..)`): one way to make money, for 165 currencies.
- **No `MoneyBag` of mixed currencies**, no Money with a custom scale: `ExactMoney` covers the
  extra precision, and `Prices` covers "one amount per currency".
- **No public rates model.** `ExchangeRate` is a value; the table is the package's.

## Rates across servers

- The table is keyed by `(provider, date, base, quote)`, unique. A refresh is one upsert per
  provider table, sorted by key, retried on a deadlock: every server may run it at once, and the
  scheduled `currency:refresh` runs on every server (no `on_one_server`).
- Lookups read the database; the cache only keeps a provider's table for a date
  (`CURRENCY_CACHE_TTL`), and a refresh forgets the entries it changed.
- A rate is used for a date when it's the provider's latest on or before that date, at most
  `CURRENCY_MAX_RATE_AGE` days older (7). Otherwise `Error::NoRate`.
- Cross rates come from one provider's table on one date: direct, inverse, or through the table's
  base, rounded to 15 significant digits, and the conversion multiplies by that recorded value,
  so `money × rate.value`, rounded, is always the result.
