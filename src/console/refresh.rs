use laravel::console::{Console, clap};
use laravel::time::civil::Date;

use crate::ExchangeRate;

/// Fetch exchange rates from the providers and store them. Safe on every server at once.
#[derive(clap::Parser)]
#[command(name = "currency:refresh")]
pub struct RefreshCommand {
    /// The rates in force on this date, such as 2026-12-04, instead of the latest.
    #[arg(long)]
    date: Option<Date>,
    /// Only this provider, such as ecb.
    #[arg(long)]
    provider: Option<String>,
}

#[laravel::console::command]
impl RefreshCommand {
    async fn handle(self, console: &mut Console) -> laravel::Result<()> {
        let mut refresh = ExchangeRate::refresh();
        if let Some(date) = self.date {
            refresh = refresh.on(date);
        }
        if let Some(provider) = &self.provider {
            refresh = refresh.provider(provider);
        }
        for refreshed in refresh.await? {
            console.success(format!(
                "{}: stored {} rates for {}.",
                refreshed.provider, refreshed.rates, refreshed.date
            ));
        }
        Ok(())
    }
}
