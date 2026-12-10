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
            // Text, as SQLite's decimal is a float: every database keeps the 12 decimals exactly.
            table.string("rate").length(32);
            table.timestamps();
            table.unique(["provider", "date", "base", "quote"]);
        })
        .await
}
