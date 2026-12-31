mod cli;
mod tui;

use anyhow::{Result, anyhow};
use clap::Parser;
use colored::*;
use dotenv::dotenv;
use redman::{AppConfig, DownloadOptions, ListOptions, RedmanService};

use crate::cli::{
    Args, Commands, print_download_event, print_download_summary, print_fetch_summary,
    print_list_result, print_stats,
};

#[tokio::main]
async fn main() {
    if let Err(err) = run().await {
        eprintln!("{} {:#}", "✗".red().bold(), err);
        std::process::exit(1);
    }
}

async fn run() -> Result<()> {
    dotenv().ok();
    let args = Args::parse();
    let config = AppConfig::load(&args.to_cli_overrides())?;
    let _ = config.base_url_parsed()?;
    let service = RedmanService::new(config.clone());

    match args.command {
        Commands::Fetch {
            ftype,
            id,
            weight,
            verbose,
        } => {
            println!(
                "{} {} {}...",
                "Fetching".green().bold(),
                ftype.to_string().bright_white(),
                id.to_string().cyan()
            );
            let effective_weight = weight.unwrap_or(config.weight);
            let summary = service.fetch(ftype, id, effective_weight).await?;
            print_fetch_summary(&summary, verbose);
        }
        Commands::List {
            all,
            sort,
            limit,
            search,
            ..
        } => {
            let result = service.list_torrents(&ListOptions {
                include_all: all,
                sort,
                limit,
                search,
            })?;
            print_list_result(&result, all);
        }
        Commands::Download { .. } => {
            let opts = DownloadOptions {
                number: config.number,
                use_fl: !config.no_fl,
                freeload_only: config.freeload_only,
            };
            let summary = service
                .download_batch(&opts, |event| print_download_event(&event))
                .await?;
            print_download_summary(&summary);
            if !summary.failed.is_empty() {
                return Err(anyhow!(
                    "{} torrent(s) failed to download",
                    summary.failed.len()
                ));
            }
        }
        Commands::Stats => {
            let stats = service.stats()?;
            print_stats(&stats);
        }
        Commands::Tui { .. } => {
            config.require_pool()?;
            tui::run(service).await?;
        }
    }

    Ok(())
}
