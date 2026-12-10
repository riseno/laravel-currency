//! The migration helper for money columns.

use laravel::db::schema::Blueprint;

/// `table.money("price")` in a migration: the two columns a `#[embed] price: Money` field reads,
/// `price_amount` (a big integer of minor units) and `price_currency` (the code).
///
/// ```
/// use laravel::db::Transaction;
/// use laravel_currency::MoneyBlueprint;
///
/// pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
///     tx.schema()
///         .create("products", |table| {
///             table.id();
///             table.money("price");
///             table.json("prices");
///         })
///         .await
/// }
/// ```
pub trait MoneyBlueprint {
    /// Adds `<name>_amount` and `<name>_currency`.
    fn money(&mut self, name: &str);
}

impl MoneyBlueprint for Blueprint {
    fn money(&mut self, name: &str) {
        self.big_integer(format!("{name}_amount"));
        self.string(format!("{name}_currency")).length(8);
    }
}
