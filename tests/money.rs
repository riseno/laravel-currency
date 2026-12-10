//! Storing and showing money: model columns, JSON, price lists, validation, the visitor's
//! currency and the `money` filter, through an application.

mod common;

use common::{Product, cluster, cluster_with, ecb_rates, money};
use laravel::db::{self, col, values};
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::testing::prelude::*;
use laravel_currency::{Currency, Error, Money, Prices, Rounding, VisitorCurrency, rules};
use serde_json::json;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_embedded_money_field_is_two_columns_with_typed_queries() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let prices = Prices::new(money("49.00", "USD")).set(money("45.00", "EUR"));
            let mut product = create!(Product { name: "Ticket", price: money("49.00", "USD"), prices })
                .await
                .unwrap();
            create!(Product {
                name: "Poster",
                price: money("1500", "JPY"),
                prices: (Prices::new(money("1500", "JPY"))),
            })
            .await
            .unwrap();

            let found = Product::find(product.id).await.unwrap().unwrap();
            assert_eq!(found.price, money("49.00", "USD"));
            assert_eq!(found.prices.get("EUR"), Some(money("45.00", "EUR")));

            let usd = Currency::of("USD").unwrap();
            let count = |filter| async move { Product::query().filter(filter).count().await.unwrap() };
            assert_eq!(count(Product::price.amount.gt(1000)).await, 2);
            assert_eq!(count(Product::price.amount.gt(2000)).await, 1);
            assert_eq!(count(Product::price.currency.eq(usd)).await, 1);
            assert_eq!(count(Product::price.eq(&money("49.00", "USD"))).await, 1);
            assert_eq!(count(Product::price.ne(&money("49.00", "USD"))).await, 1);

            let json = serde_json::to_value(&found).unwrap();
            assert_eq!(json["price"], json!({ "amount": 4900, "currency": "USD" }));
            assert_eq!(
                json["prices"],
                json!([{ "amount": 4900, "currency": "USD" }, { "amount": 4500, "currency": "EUR" }])
            );

            update!(product { price: money("59.00", "USD") }).await.unwrap();
            let columns: (i64, String) = db::table("products")
                .filter(col("id").eq(product.id))
                .select(["price_amount", "price_currency"])
                .first()
                .await
                .unwrap()
                .unwrap();
            assert_eq!(columns, (5900, "USD".to_owned()));
        })
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rows_with_lowercase_codes_load_and_unknown_codes_say_what_to_define() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            // As laravel-ticketing 0.1 wrote its money: Stripe's lowercase codes.
            let now = laravel::now().timestamp();
            db::table("products")
                .insert(values! {
                    name: "Old", price_amount: 4900, price_currency: "usd",
                    prices: "[]", created_at: now, updated_at: now,
                })
                .await
                .unwrap();
            let error = Product::query().first().await.unwrap_err();
            assert!(error.to_string().contains("at least one price"), "{error}");
            db::table("products")
                .update(values! { prices: r#"[{"amount":4900,"currency":"usd"}]"# })
                .await
                .unwrap();
            let old = Product::query().first().await.unwrap().unwrap();
            assert_eq!(old.price, money("49.00", "USD"));

            db::table("products")
                .update(values! { price_currency: "XPT" })
                .await
                .unwrap();
            let error = Product::query().first().await.unwrap_err();
            assert!(
                error.to_string().contains("Currency::define(\"XPT\""),
                "{error}"
            );
        })
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_price_list_falls_back_to_converting_its_base_price() {
    let cluster = cluster(1).await;
    ecb_rates(&cluster.rates);
    cluster
        .app()
        .command("currency:refresh")
        .await
        .assert_successful();
    cluster
        .on(0, async || {
            let prices = Prices::new(money("49.00", "USD")).set(money("45.00", "EUR"));
            assert_eq!(
                prices.in_currency("EUR", Rounding::Up).await.unwrap(),
                money("45.00", "EUR")
            );
            assert_eq!(
                prices.in_currency("USD", Rounding::Up).await.unwrap(),
                money("49.00", "USD")
            );
            // 49 USD at 0.768475356978351 is 37.6552924919... GBP.
            assert_eq!(
                prices.in_currency("GBP", Rounding::Up).await.unwrap(),
                money("37.66", "GBP")
            );
            assert_eq!(
                prices.in_currency("GBP", Rounding::Down).await.unwrap(),
                money("37.65", "GBP")
            );
            let error = prices.in_currency("KWD", Rounding::Up).await.unwrap_err();
            assert!(matches!(
                Error::from_laravel(&error),
                Some(Error::NoRate { .. })
            ));
            assert!(prices.in_currency("nope", Rounding::Up).await.is_err());
        })
        .await;
}

#[laravel::input]
#[validate(anyone)]
pub struct StoreProduct {
    #[validate(required, rules::currency().only(["USD", "EUR", "JPY"]))]
    pub currency: String,
    #[validate(required, rules::amount().min("0.50").max("10000"))]
    pub price: Decimal,
}

async fn store(Valid(input): Valid<StoreProduct>) -> laravel::Result<Json<Money>> {
    Ok(Json(Money::of(&input.price, &input.currency)?))
}

#[laravel::input]
#[validate(anyone)]
pub struct StoreRefund {
    #[validate(required, rules::amount().positive())]
    pub amount: Money,
}

async fn refund(Valid(input): Valid<StoreRefund>) -> Json<Money> {
    Json(input.amount)
}

#[laravel::input]
#[validate(anyone)]
pub struct StoreTip {
    #[validate(required, rules::amount().currency("USD"))]
    pub tip: String,
}

async fn tip(Valid(input): Valid<StoreTip>) -> laravel::Result<Json<Money>> {
    Ok(Json(Money::of(&input.tip, "USD")?))
}

#[laravel::input]
#[validate(anyone)]
pub struct StoreDeposit {
    #[validate(required)]
    pub currency: Currency,
    #[validate(required, rules::amount())]
    pub amount: String,
}

async fn deposit(Valid(input): Valid<StoreDeposit>) -> laravel::Result<Json<Money>> {
    Ok(Json(Money::of(&input.amount, input.currency)?))
}

async fn shown(VisitorCurrency(currency): VisitorCurrency) -> String {
    currency.code().to_owned()
}

async fn page() -> laravel::Result<String> {
    let price = money("1234.50", "EUR");
    Ok(view("test::price", data! { price => price })
        .render()?
        .into_string())
}

fn routes(
    builder: laravel::foundation::ApplicationBuilder,
) -> laravel::foundation::ApplicationBuilder {
    builder
        .with_routing(|routing, _| {
            routing.api(|route| {
                route.post("/products", store);
                route.post("/refunds", refund);
                route.post("/tips", tip);
                route.post("/deposits", deposit);
                route.get("/currency", shown);
            });
            routing.web(|route| {
                route.get("/currency", shown);
                route.get("/price", page);
            });
        })
        .with_views(|views, _| {
            views.namespace("test", laravel::embed!("tests/views"));
        })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn amounts_and_currencies_are_validated_with_messages_that_say_what_fits() {
    let cluster = cluster_with(1, |builder, _| routes(builder)).await;
    let app = cluster.app();
    app.post("/api/products")
        .json(json!({ "currency": "USD", "price": "49.99" }))
        .await
        .assert_ok()
        .assert_json(json!({ "amount": 4999, "currency": "USD" }));
    app.post("/api/products")
        .json(json!({ "currency": "JPY", "price": 5000 }))
        .await
        .assert_ok()
        .assert_json(json!({ "amount": 5000, "currency": "JPY" }));
    app.post("/api/products")
        .json(json!({ "currency": "JPY", "price": "5.5" }))
        .await
        .assert_invalid_messages(&[("price", "at most 0 decimals in JPY")]);
    app.post("/api/products")
        .json(json!({ "currency": "GBP", "price": "1" }))
        .await
        .assert_invalid_messages(&[("currency", "one of these currencies: USD, EUR, JPY")])
        .assert_valid(&["price"]);
    app.post("/api/products")
        .json(json!({ "currency": "XYZ", "price": "1" }))
        .await
        .assert_invalid_messages(&[("currency", "a currency code, such as USD")]);
    // A `Decimal` field refuses what isn't a number itself; a `String` field leaves it to the rule.
    app.post("/api/products")
        .json(json!({ "currency": "EUR", "price": "1,000" }))
        .await
        .assert_invalid(&["price"]);
    app.post("/api/tips")
        .json(json!({ "tip": "1,000" }))
        .await
        .assert_invalid_messages(&[("tip", "an amount, such as 49.99")]);
    app.post("/api/tips")
        .json(json!({ "tip": "0.001" }))
        .await
        .assert_invalid_messages(&[("tip", "at most 2 decimals in USD")]);
    app.post("/api/tips")
        .json(json!({ "tip": "2.50" }))
        .await
        .assert_ok();
    // A `Currency` field: the rule reads it as its code.
    app.post("/api/deposits")
        .json(json!({ "currency": "kwd", "amount": "1.5" }))
        .await
        .assert_ok()
        .assert_json(json!({ "amount": 1500, "currency": "KWD" }));
    app.post("/api/deposits")
        .json(json!({ "currency": "KWD", "amount": "1.0005" }))
        .await
        .assert_invalid_messages(&[("amount", "at most 3 decimals in KWD")]);
    app.post("/api/deposits")
        .json(json!({ "currency": "XYZ", "amount": "1" }))
        .await
        .assert_invalid(&["currency"]);
    app.post("/api/products")
        .json(json!({ "currency": "EUR", "price": "0.10" }))
        .await
        .assert_invalid_messages(&[("price", "at least 0.50")]);
    app.post("/api/products")
        .json(json!({ "currency": "EUR", "price": "10000.01" }))
        .await
        .assert_invalid_messages(&[("price", "at most 10000")]);

    // A money object, as the JSON of a model or event carries it.
    app.post("/api/refunds")
        .json(json!({ "amount": { "amount": 500, "currency": "USD" } }))
        .await
        .assert_ok()
        .assert_json(json!({ "amount": 500, "currency": "USD" }));
    app.post("/api/refunds")
        .json(json!({ "amount": { "amount": -500, "currency": "USD" } }))
        .await
        .assert_invalid_messages(&[("amount", "more than zero")]);
    app.post("/api/refunds")
        .json(json!({ "amount": { "amount": 500, "currency": "XYZ" } }))
        .await
        .assert_invalid(&["amount"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_visitors_currency_comes_from_their_choice_cloudflare_or_their_language() {
    let cluster = cluster_with(1, |builder, _| {
        routes(builder).with_envs([
            ("CURRENCY_DEFAULT", "EUR"),
            ("CURRENCY_SUPPORTED", "USD,EUR,GBP,JPY,CHF"),
        ])
    })
    .await;
    let app = cluster.app();
    assert_eq!(app.get("/currency").await.text(), "EUR");
    assert_eq!(
        app.get("/currency")
            .header("cf-ipcountry", "CH")
            .await
            .text(),
        "CHF"
    );
    assert_eq!(
        app.get("/currency")
            .header("cf-ipcountry", "XX")
            .await
            .text(),
        "EUR"
    );
    assert_eq!(
        app.get("/currency")
            .header("accept-language", "ja")
            .await
            .text(),
        "JPY"
    );
    assert_eq!(
        app.get("/currency")
            .header("accept-language", "fr-FR;q=0.5, en-GB")
            .await
            .text(),
        "GBP"
    );
    // Brazil's real isn't supported, so the next language decides.
    assert_eq!(
        app.get("/currency")
            .header("accept-language", "pt-BR, en-US;q=0.8")
            .await
            .text(),
        "USD"
    );
    assert_eq!(
        app.get("/currency")
            .header("cf-ipcountry", "GB")
            .header("accept-language", "ja")
            .await
            .text(),
        "GBP"
    );

    // The visitor's choice wins, and their session keeps it.
    let chose = app
        .get("/currency?currency=jpy")
        .header("cf-ipcountry", "GB")
        .await;
    assert_eq!(chose.text(), "JPY");
    chose.assert_session_has("currency", "JPY");
    let later = app
        .get("/currency")
        .header("cf-ipcountry", "GB")
        .with_cookies_from(&chose)
        .await;
    assert_eq!(later.text(), "JPY");
    // An unsupported choice is ignored.
    assert_eq!(
        app.get("/currency?currency=BRL")
            .header("cf-ipcountry", "CH")
            .await
            .text(),
        "CHF"
    );
    // A route without a session takes the choice for the request alone.
    assert_eq!(app.get("/api/currency?currency=GBP").await.text(), "GBP");
    assert_eq!(app.get("/api/currency").await.text(), "EUR");
}

#[cfg(feature = "minijinja")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_money_filter_formats_in_the_apps_locale_or_the_one_given() {
    let cluster = cluster_with(1, |builder, _| {
        routes(builder).with_env("CURRENCY_LOCALE", "fr-FR")
    })
    .await;
    cluster
        .app()
        .get("/price")
        .await
        .assert_ok()
        .assert_see("1\u{202f}234,50\u{a0}€ | 1.234,50\u{a0}€");
    cluster
        .on(0, async || {
            assert_eq!(money("1234.50", "EUR").format(), "1\u{202f}234,50\u{a0}€")
        })
        .await;
}
