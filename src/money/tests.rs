use std::cmp::Ordering;

use super::*;

fn usd(text: &str) -> Money {
    Money::of(text, "USD").unwrap()
}

fn texts(amounts: &[Money]) -> Vec<String> {
    amounts.iter().map(ToString::to_string).collect()
}

#[test]
fn constructors_take_major_and_minor_units() {
    assert_eq!(usd("49.99").amount, 4999);
    assert_eq!(usd("-0.5").amount, -50);
    assert_eq!(Money::of(12, "USD").unwrap().amount, 1200);
    assert_eq!(Money::of(12, "JPY").unwrap().amount, 12);
    assert_eq!(Money::of("1.234", "KWD").unwrap().amount, 1234);
    let decimal: Decimal = "19.90".parse().unwrap();
    assert_eq!(Money::of(decimal, "EUR").unwrap().amount, 1990);
    assert_eq!(
        Money::of_minor(1990, "eur").unwrap(),
        Money::of("19.9", "EUR").unwrap()
    );
    assert!(Money::zero("CHF").unwrap().is_zero());
}

#[test]
fn bad_input_is_an_error_that_says_what_to_do() {
    assert_eq!(
        Money::of("49.999", "USD").unwrap_err(),
        Error::TooPrecise {
            amount: "49.999".into(),
            currency: Currency::of("USD").unwrap(),
            decimals: 2,
        }
    );
    assert!(
        Money::of("5.5", "JPY")
            .unwrap_err()
            .to_string()
            .contains("round it first")
    );
    for text in ["49,99", "1e3", "", "$5", "NaN", "5 USD"] {
        assert!(
            matches!(Money::of(text, "USD"), Err(Error::InvalidNumber { .. })),
            "{text:?}"
        );
    }
    assert!(matches!(
        Money::of(1, "XYZ"),
        Err(Error::UnknownCurrency { .. })
    ));
    assert!(
        Money::of(1, "XYZ")
            .unwrap_err()
            .to_string()
            .contains("Currency::define")
    );
    assert_eq!(
        Money::of("92233720368547758.08", "USD"),
        Err(Error::Overflow)
    );
    assert_eq!(
        Money::of("92233720368547758.07", "USD").unwrap().amount,
        i64::MAX
    );
    // i64::MIN is outside money's range wherever money comes in, so abs and negate stay exact.
    assert_eq!(Money::of_minor(i64::MIN, "USD"), Err(Error::Overflow));
    assert!(
        serde_json::from_str::<Money>(r#"{"amount":-9223372036854775808,"currency":"USD"}"#)
            .is_err()
    );
}

#[test]
fn adding_and_subtracting_refuse_another_currency() {
    assert_eq!(usd("0.10").add(usd("0.20")).unwrap(), usd("0.30"));
    assert_eq!(usd("1.00").subtract(usd("1.01")).unwrap(), usd("-0.01"));
    let euros = Money::of(5, "EUR").unwrap();
    let mismatch = usd("1").add(euros).unwrap_err();
    assert_eq!(
        mismatch,
        Error::CurrencyMismatch {
            expected: Currency::of("USD").unwrap(),
            found: Currency::of("EUR").unwrap(),
        }
    );
    assert!(
        mismatch
            .to_string()
            .contains("convert the EUR amount first")
    );
    assert!(usd("1").subtract(euros).is_err());
    assert!(usd("1").compare(euros).is_err());
    assert!(usd("1").greater_than(euros).is_err());
    let most = Money::of_minor(i64::MAX, "USD").unwrap();
    assert_eq!(most.add(usd("0.01")), Err(Error::Overflow));
    assert_eq!(most.negate().subtract(usd("0.01")), Err(Error::Overflow));
}

#[test]
fn comparisons_and_signs() {
    assert_eq!(usd("1").compare(usd("2")).unwrap(), Ordering::Less);
    assert!(usd("2").greater_than(usd("1")).unwrap());
    assert!(!usd("1").greater_than(usd("1")).unwrap());
    assert!(usd("1").greater_than_or_equal(usd("1")).unwrap());
    assert!(usd("1").less_than(usd("2")).unwrap());
    assert!(usd("2").less_than_or_equal(usd("2")).unwrap());
    assert!(usd("0.01").is_positive() && !usd("0.01").is_negative() && !usd("0.01").is_zero());
    assert!(usd("-0.01").is_negative() && !usd("-0.01").is_positive());
    assert!(usd("0").is_zero() && !usd("0").is_positive() && !usd("0").is_negative());
    assert_eq!(usd("-3").abs(), usd("3"));
    assert_eq!(usd("3").abs(), usd("3"));
    assert_eq!(usd("3").negate(), usd("-3"));
    assert_eq!(usd("0").negate(), usd("0"));
    // Money never holds i64::MIN, and a field set to it by hand still negates without a panic.
    let lowest = Money {
        amount: i64::MIN,
        currency: Currency::of("USD").unwrap(),
    };
    assert_eq!(lowest.negate().amount, i64::MAX);
    assert_eq!(lowest.abs().amount, i64::MAX);
    assert_ne!(usd("1"), Money::of(1, "EUR").unwrap());
}

#[test]
fn times_never_rounds_and_multiply_rounds_as_told() {
    assert_eq!(usd("49.00").times(3).unwrap(), usd("147"));
    assert_eq!(usd("49.00").times(-1).unwrap(), usd("-49"));
    assert_eq!(
        Money::of_minor(i64::MAX, "USD").unwrap().times(2),
        Err(Error::Overflow)
    );
    let price = usd("19.99");
    assert_eq!(
        price.multiply("0.0825", Rounding::HalfUp).unwrap(),
        usd("1.65")
    );
    assert_eq!(price.multiply("0.0825", Rounding::Up).unwrap(), usd("1.65"));
    assert_eq!(
        price.multiply("0.0825", Rounding::Down).unwrap(),
        usd("1.64")
    );
    assert_eq!(
        price.multiply(2, Rounding::Unnecessary).unwrap(),
        usd("39.98")
    );
    assert!(matches!(
        price.multiply("0.0825", Rounding::Unnecessary),
        Err(Error::RoundingNecessary { .. })
    ));
    assert!(matches!(
        price.multiply("abc", Rounding::Up),
        Err(Error::InvalidNumber { .. })
    ));
}

#[test]
fn a_tie_rounds_by_the_mode() {
    // 0.25 USD / 2 is 0.125: a tie between 0.12 and 0.13, either way of zero.
    let rows = [
        (Rounding::Up, "0.13", "-0.13"),
        (Rounding::Down, "0.12", "-0.12"),
        (Rounding::Ceiling, "0.13", "-0.12"),
        (Rounding::Floor, "0.12", "-0.13"),
        (Rounding::HalfUp, "0.13", "-0.13"),
        (Rounding::HalfDown, "0.12", "-0.12"),
        (Rounding::HalfCeiling, "0.13", "-0.12"),
        (Rounding::HalfFloor, "0.12", "-0.13"),
        (Rounding::HalfEven, "0.12", "-0.12"),
    ];
    for (mode, up, down) in rows {
        assert_eq!(usd("0.25").divide(2, mode).unwrap(), usd(up), "{mode:?}");
        assert_eq!(usd("-0.25").divide(2, mode).unwrap(), usd(down), "{mode:?}");
    }
    assert_eq!(
        usd("0.35").divide(2, Rounding::HalfEven).unwrap(),
        usd("0.18")
    );
    assert!(usd("0.25").divide(2, Rounding::Unnecessary).is_err());
    assert_eq!(usd("1").divide(0, Rounding::Up), Err(Error::DivisionByZero));
    assert_eq!(
        usd("1").divide("0.00", Rounding::Up),
        Err(Error::DivisionByZero)
    );
}

#[test]
fn a_near_tie_is_not_a_tie() {
    // 0.125000001 is past the tie, so even HalfDown goes up; 0.124999999 is short of it.
    assert_eq!(
        usd("1")
            .multiply("0.125000001", Rounding::HalfDown)
            .unwrap(),
        usd("0.13")
    );
    assert_eq!(
        usd("1").multiply("0.124999999", Rounding::HalfUp).unwrap(),
        usd("0.12")
    );
}

#[test]
fn exact_money_rounds_once() {
    let bill = usd("100.00");
    assert_eq!(
        bill.exact()
            .divide(3)
            .multiply(3)
            .round(Rounding::Unnecessary)
            .unwrap(),
        bill
    );
    // Rounding each step loses a cent that rounding once keeps.
    let stepwise = bill.divide(3, Rounding::HalfUp).unwrap().times(2).unwrap();
    let once = bill
        .exact()
        .divide(3)
        .multiply(2)
        .round(Rounding::HalfUp)
        .unwrap();
    assert_eq!((stepwise, once), (usd("66.66"), usd("66.67")));
    let total = bill
        .exact()
        .multiply("1.0825")
        .add(usd("4.95"))
        .subtract(usd("0.01"));
    assert_eq!(total.round(Rounding::HalfUp).unwrap(), usd("113.19"));
    let per_token = ExactMoney::of("0.000015", "USD").unwrap();
    assert_eq!(
        per_token
            .clone()
            .multiply(12_345)
            .round(Rounding::Up)
            .unwrap(),
        usd("0.19")
    );
    assert_eq!(
        per_token.multiply(12_345).round(Rounding::Down).unwrap(),
        usd("0.18")
    );
}

#[test]
fn exact_money_reports_the_first_mistake_when_rounded() {
    let euros = Money::of(1, "EUR").unwrap();
    assert!(matches!(
        usd("1").exact().add(euros).multiply(2).round(Rounding::Up),
        Err(Error::CurrencyMismatch { .. })
    ));
    assert!(matches!(
        usd("1").exact().multiply("x").divide(0).round(Rounding::Up),
        Err(Error::InvalidNumber { .. })
    ));
    assert_eq!(
        usd("1").exact().divide(0).multiply("x").round(Rounding::Up),
        Err(Error::DivisionByZero)
    );
    assert!(matches!(
        ExactMoney::of(1, "nope"),
        Err(Error::UnknownCurrency { .. })
    ));
    assert!(matches!(
        usd("1").exact().divide(3).round(Rounding::Unnecessary),
        Err(Error::RoundingNecessary { amount, .. }) if amount == "0.33333333"
    ));
}

#[test]
fn allocate_loses_no_cent_and_gives_leftovers_to_the_largest_remainders() {
    assert_eq!(
        texts(&usd("100").allocate(&[70, 30]).unwrap()),
        ["70.00 USD", "30.00 USD"]
    );
    assert_eq!(
        texts(&usd("0.10").allocate(&[1, 99]).unwrap()),
        ["0.00 USD", "0.10 USD"]
    );
    // 1.5 and 3.5 cents: a tie for the cent left over, which the earlier part gets.
    assert_eq!(
        texts(&usd("0.05").allocate(&[3, 7]).unwrap()),
        ["0.02 USD", "0.03 USD"]
    );
    assert_eq!(
        texts(&usd("-0.05").allocate(&[3, 7]).unwrap()),
        ["-0.02 USD", "-0.03 USD"]
    );
    assert_eq!(
        texts(&usd("0.05").allocate(&[2, 8]).unwrap()),
        ["0.01 USD", "0.04 USD"]
    );
    assert_eq!(
        texts(&usd("0.01").allocate(&[0, 1, 1]).unwrap()),
        ["0.00 USD", "0.01 USD", "0.00 USD"]
    );
    assert_eq!(
        texts(&usd("5").allocate(&[0, 0, 1]).unwrap()),
        ["0.00 USD", "0.00 USD", "5.00 USD"]
    );
    assert!(matches!(
        usd("5").allocate(&[0, 0]),
        Err(Error::InvalidRatios { .. })
    ));
    assert!(matches!(
        usd("5").allocate(&[]),
        Err(Error::InvalidRatios { .. })
    ));
    // A large amount and large ratios still add up.
    let most = Money::of_minor(i64::MAX, "USD").unwrap();
    let parts = most.allocate(&[u64::MAX, 1, u64::MAX / 3]).unwrap();
    assert_eq!(Money::sum(&parts).unwrap(), most);
}

#[test]
fn every_allocation_and_split_adds_up() {
    let amounts = [
        0, 1, 2, 7, 10, 99, 100, 101, 999, 1_000_003, -1, -7, -1_000_003,
    ];
    let ratios: [&[u64]; 6] = [
        &[1],
        &[1, 1],
        &[1, 2, 3],
        &[50, 0, 50],
        &[33, 33, 34],
        &[7, 1, 1, 1, 13],
    ];
    for amount in amounts {
        let money = Money::of_minor(amount, "EUR").unwrap();
        for ratio in ratios {
            let parts = money.allocate(ratio).unwrap();
            assert_eq!(Money::sum(&parts).unwrap(), money, "{amount} by {ratio:?}");
            for (part, &share) in parts.iter().zip(ratio) {
                assert!(share > 0 || part.is_zero(), "{amount} by {ratio:?}");
                assert!(
                    part.amount.signum() * amount.signum() >= 0,
                    "{amount} by {ratio:?}"
                );
            }
        }
        for n in 1..=12 {
            let parts = money.split(n).unwrap();
            assert_eq!(parts.len(), n);
            assert_eq!(Money::sum(&parts).unwrap(), money, "{amount} into {n}");
            let (least, most) = (Money::min(&parts).unwrap(), Money::max(&parts).unwrap());
            assert!(most.amount - least.amount <= 1, "{amount} into {n}");
            assert!(
                parts
                    .windows(2)
                    .all(|pair| pair[0].abs().amount >= pair[1].abs().amount)
            );
        }
    }
    assert_eq!(
        texts(&usd("100").split(3).unwrap()),
        ["33.34 USD", "33.33 USD", "33.33 USD"]
    );
    assert!(matches!(
        usd("1").split(0),
        Err(Error::InvalidRatios { .. })
    ));
}

#[test]
fn sum_min_and_max() {
    let lines = [usd("19.99"), usd("5.01"), usd("-1.00")];
    assert_eq!(Money::sum(lines).unwrap(), usd("24.00"));
    assert_eq!(Money::sum(lines.iter()).unwrap(), usd("24.00"));
    assert_eq!(Money::sum(lines.to_vec()).unwrap(), usd("24.00"));
    assert_eq!(Money::min(lines).unwrap(), usd("-1.00"));
    assert_eq!(Money::max(lines).unwrap(), usd("19.99"));
    let none: [Money; 0] = [];
    assert_eq!(Money::sum(none), Err(Error::Empty { operation: "sum" }));
    assert!(
        Money::sum(none)
            .unwrap_err()
            .to_string()
            .contains("Money::zero")
    );
    assert!(Money::min(none).is_err() && Money::max(none).is_err());
    let mixed = [usd("1"), Money::of(1, "EUR").unwrap()];
    assert!(Money::sum(mixed).is_err() && Money::min(mixed).is_err() && Money::max(mixed).is_err());
}

#[test]
fn shown_to_machines_and_people() {
    assert_eq!(usd("5").to_string(), "5.00 USD");
    assert_eq!(usd("-0.05").to_string(), "-0.05 USD");
    assert_eq!(Money::of(5000, "JPY").unwrap().to_string(), "5000 JPY");
    assert_eq!(Money::of("5.125", "KWD").unwrap().to_string(), "5.125 KWD");
    assert_eq!(format!("{:?}", usd("5")), "Money(5.00 USD)");
    assert_eq!(usd("49").to_decimal().to_string(), "49.00");
    assert_eq!(usd("1234.5").format(), "$1,234.50");
    assert_eq!(usd("-1234.5").format(), "-$1,234.50");
    let euros = Money::of("1234.5", "EUR").unwrap();
    assert_eq!(euros.format_locale("de-DE"), "1.234,50\u{a0}€");
    assert_eq!(euros.format_locale("fr_FR"), "1\u{202f}234,50\u{a0}€");
    assert_eq!(euros.format_locale("nl-NL"), "€\u{a0}1.234,50");
    assert_eq!(usd("5").format_locale("en-CA"), "US$5.00");
    assert_eq!(
        Money::of("1234.5", "CHF").unwrap().format_locale("de-CH"),
        "CHF\u{a0}1'234.50"
    );
    assert_eq!(
        Money::of(1234567, "INR").unwrap().format_locale("en-IN"),
        "₹12,34,567.00"
    );
    assert_eq!(
        Money::of(1250, "ISK").unwrap().format_locale("is-IS"),
        "1.250\u{a0}kr."
    );
    // Text that isn't a locale is English, an unknown language CLDR's root; a defined currency
    // shows its code.
    assert_eq!(usd("5").format_locale("!!"), "$5.00");
    assert_eq!(usd("5").format_locale("xx"), "US$\u{a0}5.00");
    Currency::define("PTS", 0).unwrap();
    assert_eq!(
        Money::of(1250, "PTS").unwrap().format_locale("de"),
        "1.250\u{a0}PTS"
    );
}

#[test]
fn every_amount_is_shown_as_it_is_in_the_locales_pattern() {
    // A defined currency takes the locale's pattern, with its code where a symbol goes, as ICU
    // does for an ISO currency it has no symbol for (CHF in English).
    Currency::define("PTS", 0).unwrap();
    let points = Money::of(1250, "PTS").unwrap();
    assert_eq!(points.format_locale("en"), "PTS\u{a0}1,250");
    assert_eq!(points.format_locale("ar-EG"), "\u{200f}١٬٢٥٠\u{a0}PTS");
    assert_eq!(
        points.format_locale("he-IL"),
        "\u{200f}1,250\u{a0}\u{200f}PTS"
    );
    assert_eq!(
        Money::of(1, "CHF").unwrap().format_locale("en"),
        "CHF\u{a0}1.00"
    );
    let credit = Currency::define("CREDITS", 2).unwrap();
    assert_eq!(
        Money::of("-12.5", credit).unwrap().format_locale("en"),
        "-CREDITS\u{a0}12.50"
    );
    // CLDR shows HUF, IRR, MGA and IQD without decimals; an amount that has some keeps them.
    for (amount, code, shown) in [
        ("1.50", "HUF", "HUF\u{a0}1.50"),
        ("150", "HUF", "HUF\u{a0}150"),
        ("1.50", "IRR", "IRR\u{a0}1.50"),
        ("1.25", "MGA", "MGA\u{a0}1.25"),
        ("1.505", "IQD", "IQD\u{a0}1.505"),
        ("2", "IQD", "IQD\u{a0}2"),
    ] {
        let money = Money::of(amount, code).unwrap();
        assert_eq!(money.format_locale("en"), shown, "{money}");
    }
}

/// CLDR has no symbol for some currencies in some locales, CHF in English for one. ICU4X then
/// shows the code, which is right, and in a debug build printed the miss to stderr, once for
/// every price shown.
#[test]
fn a_currency_without_a_symbol_prints_nothing() {
    if std::env::var_os("LARAVEL_CURRENCY_FORMAT_CHILD").is_some() {
        for locale in ["en", "de-DE", "ja-JP"] {
            let _ = Money::of(1, "CHF").unwrap().format_locale(locale);
        }
        return;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "money::tests::a_currency_without_a_symbol_prints_nothing",
            "--nocapture",
        ])
        .env("LARAVEL_CURRENCY_FORMAT_CHILD", "1")
        .output()
        .unwrap();
    assert!(output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!stderr.contains("ICU4X"), "{stderr}");
}

#[test]
fn json_is_minor_units_and_a_code() {
    let price = usd("49.00");
    let json = serde_json::to_string(&price).unwrap();
    assert_eq!(json, r#"{"amount":4900,"currency":"USD"}"#);
    assert_eq!(serde_json::from_str::<Money>(&json).unwrap(), price);
    assert_eq!(
        serde_json::from_str::<Money>(r#"{"amount":4900,"currency":"usd"}"#).unwrap(),
        price
    );
    assert!(serde_json::from_str::<Money>(r#"{"amount":49.5,"currency":"USD"}"#).is_err());
    assert!(serde_json::from_str::<Money>(r#"{"amount":4900,"currency":"XYZ"}"#).is_err());
}

#[test]
fn price_lists_keep_one_price_per_currency() {
    let prices = Prices::new(usd("49"))
        .set(Money::of(45, "EUR").unwrap())
        .set(usd("50"));
    assert_eq!(prices.base(), usd("50"));
    assert_eq!(prices.all(), [usd("50"), Money::of(45, "EUR").unwrap()]);
    let json = serde_json::to_string(&prices).unwrap();
    assert_eq!(
        json,
        r#"[{"amount":5000,"currency":"USD"},{"amount":4500,"currency":"EUR"}]"#
    );
    assert_eq!(serde_json::from_str::<Prices>(&json).unwrap(), prices);
    assert!(serde_json::from_str::<Prices>("[]").is_err());
}

#[cfg(feature = "stripe")]
mod stripe {
    use super::*;

    #[test]
    fn stripe_amounts_follow_its_special_cases() {
        let cases = [
            ("49.00", "USD", 4900),
            ("5000", "JPY", 5000),
            ("100", "MGA", 100),
            ("5", "ISK", 500),
            ("5", "UGX", 500),
            ("5.120", "KWD", 5120),
            ("1045.50", "HUF", 104_550),
            ("1.50", "IQD", 150),
            ("-3.00", "USD", -300),
        ];
        for (amount, code, stripe) in cases {
            let money = Money::of(amount, code).unwrap();
            assert_eq!(money.to_stripe_amount().unwrap(), stripe, "{amount} {code}");
            assert_eq!(
                Money::from_stripe(stripe, code.to_lowercase().as_str()).unwrap(),
                money
            );
        }
        assert_eq!(usd("1").stripe_currency(), "usd");
    }

    #[test]
    fn amounts_stripe_refuses_say_how_to_round() {
        let fils = Money::of("5.125", "KWD").unwrap();
        assert!(
            fils.to_stripe_amount()
                .unwrap_err()
                .to_string()
                .contains("for_stripe")
        );
        assert_eq!(
            fils.for_stripe(Rounding::HalfUp)
                .unwrap()
                .to_stripe_amount()
                .unwrap(),
            5130
        );
        assert_eq!(fils.for_stripe(Rounding::Down).unwrap().amount, 5120);
        let ariary = Money::of("100.50", "MGA").unwrap();
        assert!(ariary.to_stripe_amount().is_err());
        assert_eq!(
            ariary
                .for_stripe(Rounding::HalfEven)
                .unwrap()
                .to_stripe_amount()
                .unwrap(),
            100
        );
        // The step and the refused amount, each in its own units.
        let message = fils.to_stripe_amount().unwrap_err().to_string();
        assert!(message.contains("in steps of 0.010 KWD"), "{message}");
        let message = Money::from_stripe(550, "isk").unwrap_err().to_string();
        assert!(message.contains("Stripe's ISK amount 550"), "{message}");
        assert!(!message.contains("0 ISK"), "{message}");
        assert!(Money::from_stripe(1, "isk").is_err());
        let points = Currency::define("STARS", 0).unwrap();
        assert!(Money::of(1, points).unwrap().to_stripe_amount().is_err());
    }

    #[test]
    fn shares_for_stripe_are_amounts_it_takes_and_add_up() {
        for (amount, code) in [
            ("10.000", "KWD"),
            ("100", "ISK"),
            ("1000", "MGA"),
            ("0.07", "USD"),
            ("999.990", "BHD"),
        ] {
            let money = Money::of(amount, code).unwrap();
            for n in 1..=7 {
                let shares = money.split_for_stripe(n).unwrap();
                assert_eq!(
                    Money::sum(&shares).unwrap(),
                    money,
                    "{amount} {code} into {n}"
                );
                assert!(
                    shares.iter().all(|share| share.to_stripe_amount().is_ok()),
                    "{amount} {code} into {n}"
                );
            }
            let shares = money.allocate_for_stripe(&[15, 85]).unwrap();
            assert_eq!(Money::sum(&shares).unwrap(), money);
        }
        assert!(
            Money::of("5.125", "KWD")
                .unwrap()
                .split_for_stripe(2)
                .is_err()
        );
    }
}
