//! The migration helpers for money and price list columns.

use laravel::db::schema::Blueprint;

/// `table.money("total")` and `table.prices("price")` in a migration: the columns a
/// `#[embed] total: Money` field and a `#[embed] price: Prices` field read.
///
/// ```
/// use laravel::db::Transaction;
/// use laravel_currency::MoneyBlueprint;
///
/// pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
///     tx.schema()
///         .create("products", |table| {
///             table.id();
///             table.prices("price");
///             table.money("cost");
///         })
///         .await
/// }
/// ```
pub trait MoneyBlueprint {
    /// Adds `<name>_amount` (a big integer of minor units) and `<name>_currency` (the code).
    fn money(&mut self, name: &str);

    /// Adds the base price's `<name>_amount` and `<name>_currency`, as [`money`](Self::money)
    /// does, and `<name>_others`, the prices set in other currencies as JSON text.
    fn prices(&mut self, name: &str);
}

impl MoneyBlueprint for Blueprint {
    fn money(&mut self, name: &str) {
        self.big_integer(format!("{name}_amount"));
        self.string(format!("{name}_currency")).length(8);
    }

    fn prices(&mut self, name: &str) {
        self.money(name);
        self.text(format!("{name}_others"));
    }
}
