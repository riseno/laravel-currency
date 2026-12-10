use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // One row per provider, date, base and quote: every server's refresh upserts the same rows.
    tx.schema()
        .create("currency_exchange_rates", |table| {
            table.id();
            table.string("provider").length(64);
            table.date("date");
            table.string("base").length(8);
            table.string("quote").length(8);
            table.decimal("rate", 30, 12);
            table.timestamps();
            table.unique(["provider", "date", "base", "quote"]);
        })
        .await
}
