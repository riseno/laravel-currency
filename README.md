# laravel-currency

Currencies, money and exchange rates for [Laravel Rust](https://laravel.com/rust): an exact
`Money` type in integer minor units, model columns, JSON, validation, locale formatting, stored
exchange rates refreshed safely across servers, price lists, the visitor's currency, and
Stripe's amounts.

## At a glance

```rust,no_run
use laravel_currency::prelude::*;

# async fn example(product: Prices, visitor: Currency) -> laravel::Result<()> {
let price = Money::of("49.00", "USD")?;                       // or Money::of_minor(4900, "USD")
let total = price.times(3)?.add(Money::of("4.95", "USD")?)?;  // Err(CurrencyMismatch) for EUR
let tax = total.multiply("0.0825", Rounding::HalfUp)?;        // rounding is always named
let shares = total.split(3)?;                                 // parts add up to the total exactly
let net = total.exact().multiply("0.9").divide(7).round(Rounding::HalfEven)?; // round once

price.format();                                // "$49.00" in CURRENCY_LOCALE
price.format_locale("de-DE");                  // "49,00 $"
// #[embed] total: Money is total_amount + total_currency; JSON {"amount":4900,"currency":"USD"}
// MiniJinja: {{ order.total|money }}; validation: rules::amount(), rules::currency()

let eur = price.convert("EUR", Rounding::HalfEven).await?;    // the stored rate, or Err(NoRate)
println!("{} at {} ({}, {})", eur.money, eur.rate.value, eur.rate.provider, eur.rate.date);
let rate = ExchangeRate::find("USD", "JPY").on(laravel::time::civil::date(2026, 12, 4)).await?;
// currency:refresh fetches ECB, Open Exchange Rates or Fixer daily (CURRENCY_REFRESH), on one server

let shown = product.in_currency(visitor, Rounding::Up).await?; // #[embed] price: Prices: set, else converted
// VisitorCurrency(visitor): ?currency=, the session, CF-IPCountry, Accept-Language, a default
// tests: ExchangeRate::fake(&app).rates(today(), "EUR", [("USD", "1.0855")]).store().await?
# #[cfg(feature = "stripe")]
price.to_stripe_amount()?;                                    // with the `stripe` feature
# Ok(()) }
```

`docs/api.md` lists every public item, setting, rule, command and error.

- [Install](#install)
- [Make money](#make-money)
- [Calculate](#calculate)
- [Store it in a model](#store-it-in-a-model)
- [Show it](#show-it)
- [Validate it](#validate-it)
- [Convert between currencies](#convert-between-currencies)
- [Keep a price per currency](#keep-a-price-per-currency)
- [Show the visitor's currency](#show-the-visitors-currency)
- [Charge it with Stripe](#charge-it-with-stripe)
- [Run on many servers](#run-on-many-servers)
- [Test your application](#test-your-application)
- [What isn't supported yet](#what-isnt-supported-yet)

## Install

Requirements: Rust 1.99 and `laravel-rust` 0.7.0. PostgreSQL, MySQL and SQLite all store money
and rates exactly. Version 0.3 is for `laravel-rust` 0.5, version 0.2 for 0.4, and version 0.1 for 0.3.

```toml
[dependencies]
laravel-currency = { version = "0.4", features = ["minijinja"] } # and "stripe" if you take payments
```

Register the provider, then run `migrate` and, once, `currency:refresh`:

```rust,no_run
# let app = laravel::Application::configure()
.with_providers(|providers| {
    providers.add(laravel_currency::CurrencyServiceProvider::new());
})
# ;
```

The provider adds the `currency_exchange_rates` table (its migration is named `0001_01_02_*`,
so it runs after the framework's and before yours), the `currency:refresh` command, scheduled
daily at 17:00 UTC, after the European Central Bank publishes, and with the `minijinja` feature
the `money` filter. Run `schedule:run` every minute from cron, as for any scheduled task. A
setting with a typo, such as `CURRENCY_DEFAULT=EUE`, stops the application starting with an
error that names it.

## Make money

```rust
use laravel_currency::{Currency, Money};

let price = Money::of("49.99", "USD")?;          // major units: text, an integer or a Decimal
let cents = Money::of_minor(4999, "USD")?;       // minor units, as Stripe and your columns count
assert_eq!(price, cents);
assert_eq!(price.amount, 4999);
assert_eq!(Money::of(5000, "JPY")?.amount, 5000); // yen have no minor unit

let points = Currency::define("PTS", 0)?;        // your own currency, such as loyalty points
assert_eq!(Money::of(1250, points)?.to_string(), "1250 PTS");
# Ok::<_, laravel_currency::Error>(())
```

`amount` is always the minor-unit integer: cents for USD, yen for JPY, fils for KWD. Every ISO
4217 currency is known with its minor unit, in any case (`"usd"` too). A float doesn't compile
(`Money::of(49.99, ..)` says to pass `"49.99"`); text with more decimals than the currency has,
or that isn't a plain number, is an error that says what to do:

```rust
use laravel_currency::{Error, Money};

assert!(matches!(Money::of("49.999", "USD"), Err(Error::TooPrecise { .. })));
assert!(matches!(Money::of("19,99", "EUR"), Err(Error::InvalidNumber { .. })));
assert!(matches!(Money::of(1, "XYZ"), Err(Error::UnknownCurrency { .. })));
```

Define your own currencies in your application's `configure()`, before
`Application::configure()`, so they exist before anything reads them: rows, settings such as
`CURRENCY_SUPPORTED=USD,PTS`, and the tests, which build the application from the same
`configure()`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_currency::Currency;

pub fn configure() -> ApplicationBuilder {
    Currency::define("PTS", 0).expect("PTS is a currency code");

    Application::configure()
    // .with_providers(..) and the rest
}
```

## Calculate

```rust
use laravel_currency::{Money, Rounding};

let price = Money::of("19.99", "USD")?;

assert_eq!(price.add(Money::of("0.01", "USD")?)?.to_string(), "20.00 USD");
assert_eq!(price.times(3)?.to_string(), "59.97 USD");                     // never rounds
assert_eq!(price.multiply("0.0825", Rounding::HalfUp)?.to_string(), "1.65 USD");
assert_eq!(price.divide(3, Rounding::Down)?.to_string(), "6.66 USD");
assert!(price.greater_than(Money::of("10", "USD")?)?);
assert!(price.add(Money::of(1, "EUR")?).is_err());                        // CurrencyMismatch
# Ok::<_, laravel_currency::Error>(())
```

Use `times(n)` for a whole quantity, such as three tickets: it can't round, so it takes no
`Rounding`. Use `multiply(factor, rounding)` for a rate, a discount or a tax, which can come out
between two cents.

Every operation is exact; one that can round takes a `Rounding`, from brick/money's ten modes
(`Up`, `Down`, `Ceiling`, `Floor`, `HalfUp`, `HalfDown`, `HalfCeiling`, `HalfFloor`,
`HalfEven`, and `Unnecessary`, which refuses to round). Comparisons and sums refuse to mix
currencies, so there are no `+` or `<` operators to do it silently.

Share an amount without losing a cent:

```rust
use laravel_currency::Money;

let bill = Money::of("100.00", "USD")?;
let shares: Vec<String> = bill.split(3)?.iter().map(ToString::to_string).collect();
assert_eq!(shares, ["33.34 USD", "33.33 USD", "33.33 USD"]);
assert_eq!(bill.allocate(&[70, 30])?[0].to_string(), "70.00 USD");
assert_eq!(Money::sum(&bill.split(7)?)?, bill);
# Ok::<_, laravel_currency::Error>(())
```

`allocate` rounds each part down and gives the minor units left over to the parts that lost the
most, never to a ratio of zero. `Money::sum`, `Money::min` and `Money::max` take any list;
`abs`, `negate`, `is_zero`, `is_positive` and `is_negative` do what they say.

To work through several steps and round once, use `exact()`. Nothing in the chain rounds, and its
one `?` reports the first mistake in it:

```rust
use laravel_currency::{ExactMoney, Money, Rounding};

let bill = Money::of("100.00", "USD")?;
assert_eq!(bill.exact().divide(3).multiply(2).round(Rounding::HalfUp)?.to_string(), "66.67 USD");

let per_token = ExactMoney::of("0.000015", "USD")?;       // finer than a cent
assert_eq!(per_token.multiply(12_345).round(Rounding::Up)?.to_string(), "0.19 USD");
# Ok::<_, laravel_currency::Error>(())
```

The chain keeps every digit, so each step costs a little more than the last. When the factors
come from a request, round between steps rather than chaining as many as it sends.

## Store it in a model

```rust,no_run
use laravel::model::{create, model};
use laravel::time::Timestamp;
use laravel_currency::Money;

#[model]
pub struct Order {
    pub id: i64,
    #[embed]
    pub total: Money, // total_amount (a big integer of minor units) and total_currency
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

# async fn example() -> laravel::Result<()> {
let order = create!(Order { total: (Money::of("49.00", "USD")?) }).await?;
let large = Order::query().filter(Order::total.amount.gt(10_000)).get().await?;
let dollars = Order::query().filter(Order::total.currency.eq(order.total.currency)).get().await?;
# Ok(()) }
```

In the migration, `table.money("total")` adds both columns (`MoneyBlueprint` is in the prelude):

```rust,no_run
use laravel::db::Transaction;
use laravel_currency::MoneyBlueprint;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("orders", |table| {
            table.id();
            table.money("total");
            table.timestamps();
        })
        .await
}
```

Money serializes as `{"amount": 4900, "currency": "USD"}`, so a model's JSON, an event's and
an API's carry one number, the same one the column and Stripe hold. A currency column is read in
any case, and a code that isn't a currency fails to load with an error that names it. A product
with a price per currency is a `Prices` field: see [Keep a price per currency](#keep-a-price-per-currency).

## Show it

```rust
use laravel_currency::Money;

let price = Money::of("1234.5", "EUR")?;
assert_eq!(price.format(), "€1,234.50");                       // CURRENCY_LOCALE, `en` by default
assert_eq!(price.format_locale("de-DE"), "1.234,50\u{a0}€");
assert_eq!(price.format_locale("fr-FR"), "1\u{202f}234,50\u{a0}€");
assert_eq!(Money::of(1234567, "INR")?.format_locale("en-IN"), "₹12,34,567.00");
assert_eq!(Money::of(5, "CHF")?.format_locale("en"), "CHF\u{a0}5.00"); // no symbol: the code
assert_eq!(price.to_string(), "1234.50 EUR");                  // for logs and machines
# Ok::<_, laravel_currency::Error>(())
```

The symbol, separators, grouping and the symbol's place come from CLDR, through ICU4X, for every
locale; a currency of your own gets the locale's pattern with its code (`PTS 1,250`). The amount
is never rounded: CLDR shows HUF without decimals, and HUF 1.50 still shows them. In MiniJinja
views (the `minijinja` feature), `none` shows nothing, for an optional price:

```html
{{ order.total|money }}            {# the app's locale #}
{{ order.total|money("ja-JP") }}
```

## Validate it

```rust
use laravel_currency::{Money, rules};

#[laravel::input]
#[validate(anyone)]
pub struct StoreProduct {
    #[validate(required, rules::currency().only(["USD", "EUR"]))]
    pub currency: String,
    #[validate(required, rules::amount().min("0.50").max("10000"))]
    pub price: String,                 // "49.99", checked against the currency's decimals
}

#[laravel::input]
#[validate(anyone)]
pub struct ApplyGiftCard {
    #[validate(required, rules::amount().currency_of_visitor())]
    pub gift_card: Money,              // {"amount": 500, "currency": "USD"}, in the visitor's
}
```

Then `Money::of(&input.price, &input.currency)?` in the handler. `rules::amount()` reads the
sibling field `currency`; `.currency_field("..")` names another, `.currency("USD")` fixes one,
and `.currency_of_visitor()` takes the [visitor's](#show-the-visitors-currency), so a EUR gift
card on a USD visit is a 422 rather than a `CurrencyMismatch` later. A money object must be in
that currency, so `{"amount": 500000, "currency": "KWD"}` fails
`rules::amount().currency("USD").max("500")`. Messages say what fits, with limits as money:
"The price field must be at most $10,000.00." and "The price field must have at most 0 decimals
in JPY."

A `String` field takes text only, so a JSON number such as `12.5` fails with the framework's
"must be a string"; a `Decimal` field takes text and numbers, but refuses text that isn't a
number (`1,000`) with the framework's message before the rule runs.

## Convert between currencies

```rust,no_run
use laravel::time::civil::date;
use laravel_currency::{ExchangeRate, Money, Rounding};

# async fn example() -> laravel::Result<()> {
let price = Money::of("49.00", "USD")?;
let conversion = price.convert("EUR", Rounding::HalfEven).await?;
store_with_the_order(conversion.money, &conversion.rate); // value, provider and date

let euros = price.convert("EUR", Rounding::HalfEven).await?.money; // the money alone
let then = price.convert("EUR", Rounding::HalfEven).on(date(2026, 12, 4)).await?;
let rate = ExchangeRate::find("GBP", "JPY").await?;
# Ok(()) }
# fn store_with_the_order(_: Money, _: &ExchangeRate) {}
```

`convert` returns a `Conversion`, the money and the rate it used, rather than the money alone:
the rate, its provider and its date are what you keep with an order to show later what a price
was converted at. Take `.money` when that's all you need.

Rates come from the providers in `CURRENCY_PROVIDERS` (`ecb` by default; `open_exchange_rates`
with `OPEN_EXCHANGE_RATES_APP_ID`; `fixer` with `FIXER_ACCESS_KEY`), tried in order. Each
provider's rates are stored as it publishes them, to 12 decimals; a pair it doesn't publish is
its inverse or a cross rate through its base currency, kept to 15 significant digits, and the
conversion uses exactly the `value` it records. A rate is used for a date when it's the
provider's last on or before that date, at most `CURRENCY_MAX_RATE_AGE` days (7) older, so a
weekend gets Friday's. Without one the error is `NoRate`, which names the providers it asked and
says to run `currency:refresh`.

A refresh leaves out a rate the table can't hold as it is: one that isn't above zero at its 12
decimals (a smaller one would be stored as zero and make every price free), or 10^18 and more.
A table dated after the date asked for, or after tomorrow for the latest, is the provider's
failure, so a feed can't set the rates of a day that hasn't come.

The ECB is free, needs no key and answers over https: it's the one to reach for on a free plan.
Fixer's free plan only answers on `http://`, which sends your access key in the clear and lets
anyone on the way change the rates you charge by, so the application refuses to start with an
`http://` `FIXER_URL` unless you also set `FIXER_ALLOW_HTTP=true` to accept that.

```shell
laravel currency:refresh                       # the latest, from every provider
laravel currency:refresh --date=2026-12-04      # a past date
laravel currency:refresh --provider=ecb
```

A provider of your own implements `RateProvider` and is given to the service provider, which
then uses the providers it's given instead of `CURRENCY_PROVIDERS`:

```rust,no_run
use laravel::time::civil::Date;
use laravel_currency::{CurrencyServiceProvider, Ecb, RateProvider, RateTable};

struct Treasury;

#[laravel_currency::async_trait]
impl RateProvider for Treasury {
    fn name(&self) -> &str {
        "treasury"
    }

    async fn fetch(&self, date: Option<Date>) -> laravel::Result<RateTable> {
        let date = date.unwrap_or_else(laravel::time::today);
        Ok(RateTable::new(date, "USD")?.rate("PTS", "100")?)
    }
}

let provider = CurrencyServiceProvider::new().provider(Treasury).provider(Ecb::new());
```

## Keep a price per currency

```rust,no_run
use laravel::model::{create, model};
use laravel::time::Timestamp;
use laravel_currency::{Money, Prices, Rounding};

#[model]
pub struct Product {
    pub id: i64,
    #[embed]
    pub price: Prices, // the base in price_amount and price_currency, the rest in price_others
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

# async fn example() -> laravel::Result<()> {
let price = Prices::new(Money::of("49.00", "USD")?).set(Money::of("45.00", "EUR")?);
let product = create!(Product { price }).await?;
let dear = Product::query().filter(Product::price.amount.gt(10_000)).get().await?;

let eur = product.price.in_currency("EUR", Rounding::Up).await?; // 45.00 EUR, as set
let gbp = product.price.in_currency("GBP", Rounding::Up).await?; // 49.00 USD converted to GBP
# Ok(()) }
```

The first price is the base, which currencies without a price of their own are converted from at
the latest rate. It's kept once: in `price_amount` and `price_currency`, the columns a `Money`
field has, so typed filters work on it; the prices set in other currencies are JSON text in
`price_others`. In the migration, `table.prices("price")` adds the three. Its JSON is a list,
the base first: `[{"amount":4900,"currency":"USD"},{"amount":4500,"currency":"EUR"}]`.

## Show the visitor's currency

```rust,no_run
use laravel_currency::{Prices, Rounding, VisitorCurrency};

pub async fn show(VisitorCurrency(currency): VisitorCurrency) -> laravel::Result<String> {
    # let prices: Prices = todo!();
    Ok(prices.in_currency(currency, Rounding::Up).await?.format())
}
```

It's the first currency the application supports (`CURRENCY_SUPPORTED`, any when empty) of: the
visitor's choice, `?currency=EUR`, which the session keeps; the session's; the `CF-IPCountry`
header Cloudflare adds; the regions of the `Accept-Language` header's languages (or a language's
likely region, so `ja` is Japan's); and `CURRENCY_DEFAULT`, or the first supported currency when
the default isn't one. Anyone can send those headers, so they only choose what to show.

Code that has the request, such as middleware or a `ValidatesRequest::rules` hook, gets it with
`VisitorCurrency::of(&request)`, and `rules::amount().currency_of_visitor()` checks money
against it. The provider's middleware keeps it for the request, on routes of the `web` and `api`
groups.

## Charge it with Stripe

With the `stripe` feature, money converts to and from Stripe's `amount`, which differs from
ISO 4217 for a few currencies:

```rust
# #[cfg(feature = "stripe")] {
use laravel_currency::{Money, Rounding};

assert_eq!(Money::of(5, "ISK")?.to_stripe_amount()?, 500);         // ISK and UGX in hundredths
assert_eq!(Money::of(100, "MGA")?.to_stripe_amount()?, 100);       // zero-decimal for Stripe
assert!(Money::of("5.125", "KWD")?.to_stripe_amount().is_err());   // three decimals end in 0
assert_eq!(Money::of("5.125", "KWD")?.for_stripe(Rounding::HalfUp)?.to_stripe_amount()?, 5130);
assert_eq!(Money::from_stripe(4900, "usd")?, Money::of("49.00", "USD")?);
let refunds = Money::of("10.000", "KWD")?.split_for_stripe(3)?;   // each one Stripe takes
# }
# Ok::<_, laravel_currency::Error>(())
```

`stripe_currency()` gives the lowercase code Stripe wants.

## Run on many servers

The database is the source of truth. `currency:refresh` runs daily at 17:00 UTC by default, or
as `CURRENCY_REFRESH` says (`hourly`, or a cron expression such as `0 */6 * * *`), and on one
server, so a cluster calls each provider once a run: Open Exchange Rates' and Fixer's plans
count calls. That needs a cache store every server shares (`database` or `redis`), as the
scheduler's `on_one_runner` does; with each server's own memory cache, every server refreshes.

That stays safe, as does a refresh run by hand on several servers at once: a provider's rates
for a date are stored as one upsert keyed by provider, date, base and quote, retried on a
deadlock, so a second run writes the same rows. Lookups read the database, and the cache only
keeps a provider's rates for a date for `CURRENCY_CACHE_TTL` seconds (3600). A refresh forgets
the entries it changed in its own cache store, so with a shared store every server sees new
rates at once; with each server's memory cache, a server that read a day's rates before they
were revised keeps them until the TTL. A lookup that finds nothing is never cached.

## Test your application

`ExchangeRate::fake(&app)` swaps the application's rate providers for a `FakeProvider`, as
`mail::fake()` swaps the mailer, on an application set up as [Install](#install) says. `store()`
then stores its rates, for every date it has, without a refresh or the clock:

```rust,no_run
use laravel::testing::prelude::*;
use laravel::time::today;
use laravel_currency::ExchangeRate;

# async fn test(app: Application) -> laravel::Result<()> {
let rates = ExchangeRate::fake(&app).rates(today(), "EUR", [("USD", "1.0855")]);
rates.store().await?;

app.get("/?currency=EUR").await.assert_ok();
rates.fail("503 Service Unavailable"); // currency:refresh now fails; rates.fetches() counts
# Ok(()) }
```

Lookups use the latest rates within `CURRENCY_MAX_RATE_AGE` days of the application's today, so
date the fake's rates `today()` or travel the clock to their date. A currency of your own in the
fake must be defined first, as [Make money](#make-money) shows. To test against the real
providers' answers, fake their URLs with Laravel's HTTP client fake; `docs/api.md` lists the URLs
and what they answer.

## What isn't supported yet

- Money is an `i64` of minor units: up to 92,233,720,368,547,758.07 in a two-decimal currency,
  and less for currencies with many decimals (a currency of your own with 18 holds about 9.2).
- `Option<Money>` model fields: `#[embed]` doesn't take an `Option` yet.
- Cash rounding (CHF to 0.05) and pretty prices (49.99) for converted prices.
- Rates through two providers (a cross rate uses one provider's rates on one date), and providers
  beyond ECB, Open Exchange Rates and Fixer.
