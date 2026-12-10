use laravel::db::Transaction;
use laravel_currency::MoneyBlueprint;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("products", |table| {
            table.id();
            table.string("name");
            table.money("price");
            table.json("prices");
            table.timestamps();
        })
        .await
}
