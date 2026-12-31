use std::path::PathBuf;

use clap::{Parser, Subcommand};
use colored::*;
use redman::{
    CliOverrides, DatabaseStats, DownloadEvent, DownloadSummary, FetchSummary, FetchType,
    ListResult, SortField, format_size,
};

#[derive(Parser)]
#[command(author, version, about = "Fetch and manage torrent collections", long_about = None)]
pub struct Args {
    /// Path to TOML configuration file
    #[arg(short, long, global = true)]
    pub config: Option<PathBuf>,

    /// Base URL for the tracker API
    #[arg(short, long, global = true)]
    pub base_url: Option<String>,

    /// Database file path for storing torrent pool data
    #[arg(short, long, global = true)]
    pub pool: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand)]
pub enum Commands {
    /// Fetch collage or artist data from API and store in database
    Fetch {
        /// The type of the group to be fetched
        #[arg(value_enum)]
        ftype: FetchType,
        /// Collage or artist ID to fetch
        id: u32,
        /// Relative weight when selecting torrents for download
        #[arg(short, long)]
        weight: Option<u32>,
        /// Show verbose output
        #[arg(short, long)]
        verbose: bool,
    },
    /// List undownloaded torrents from the pool database
    List {
        /// Show all torrents in the pool without Plex or torrent-dir filtering
        #[arg(long)]
        all: bool,
        /// Path to the Plex database file
        #[arg(long)]
        plex: Option<PathBuf>,
        /// Directory where downloaded .torrent files are stored
        #[arg(long)]
        torrent_dir: Option<PathBuf>,
        /// Sort field for output
        #[arg(long, value_enum, default_value_t = SortField::Weight)]
        sort: SortField,
        /// Maximum number of torrents to display
        #[arg(short, long)]
        limit: Option<usize>,
        /// Case-insensitive substring filter across artist, album, year, or ID
        #[arg(long)]
        search: Option<String>,
    },
    /// Add torrents not in library to the transmission client for download
    Download {
        /// The number of torrents to download
        #[arg(short, long)]
        number: Option<usize>,
        /// Path to the Plex database file
        #[arg(long)]
        plex: Option<PathBuf>,
        /// Directory where downloaded .torrent files are stored
        #[arg(long)]
        torrent_dir: Option<PathBuf>,
        /// Directory where downloaded files are stored
        #[arg(long)]
        download_dir: Option<PathBuf>,
        /// transmission-remote executable
        #[arg(long)]
        transmission_remote: Option<String>,
        /// Transmission RPC host (host:port)
        #[arg(long)]
        transmission_host: Option<String>,
        /// Transmission RPC authentication (user:pass)
        #[arg(long)]
        transmission_auth: Option<String>,
        /// Do not try to use freeleech tokens
        #[arg(long)]
        no_fl: bool,
        /// Only download freeload torrents
        #[arg(long)]
        freeload_only: bool,
    },
    /// Show statistics about stored data
    Stats,
    /// Launch interactive terminal interface
    Tui {
        /// Path to the Plex database file
        #[arg(long)]
        plex: Option<PathBuf>,
        /// Directory where downloaded .torrent files are stored
        #[arg(long)]
        torrent_dir: Option<PathBuf>,
        /// Directory where downloaded files are stored
        #[arg(long)]
        download_dir: Option<PathBuf>,
        /// transmission-remote executable
        #[arg(long)]
        transmission_remote: Option<String>,
        /// Transmission RPC host (host:port)
        #[arg(long)]
        transmission_host: Option<String>,
        /// Transmission RPC authentication (user:pass)
        #[arg(long)]
        transmission_auth: Option<String>,
        /// Do not try to use freeleech tokens
        #[arg(long)]
        no_fl: bool,
        /// Only download freeload torrents
        #[arg(long)]
        freeload_only: bool,
    },
}

impl Args {
    pub fn to_cli_overrides(&self) -> CliOverrides {
        let mut overrides = CliOverrides {
            config_path: self.config.clone(),
            base_url: self.base_url.clone(),
            pool: self.pool.clone(),
            ..Default::default()
        };

        match &self.command {
            Commands::Fetch { weight, .. } => {
                overrides.weight = *weight;
            }
            Commands::List {
                plex, torrent_dir, ..
            } => {
                overrides.plex = plex.clone();
                overrides.torrent_dir = torrent_dir.clone();
            }
            Commands::Download {
                number,
                plex,
                torrent_dir,
                download_dir,
                transmission_remote,
                transmission_host,
                transmission_auth,
                no_fl,
                freeload_only,
            } => {
                overrides.number = *number;
                overrides.plex = plex.clone();
                overrides.torrent_dir = torrent_dir.clone();
                overrides.download_dir = download_dir.clone();
                overrides.transmission_remote = transmission_remote.clone();
                overrides.transmission_host = transmission_host.clone();
                overrides.transmission_auth = transmission_auth.clone();
                overrides.no_fl = no_fl.then_some(true);
                overrides.freeload_only = freeload_only.then_some(true);
            }
            Commands::Tui {
                plex,
                torrent_dir,
                download_dir,
                transmission_remote,
                transmission_host,
                transmission_auth,
                no_fl,
                freeload_only,
            } => {
                overrides.plex = plex.clone();
                overrides.torrent_dir = torrent_dir.clone();
                overrides.download_dir = download_dir.clone();
                overrides.transmission_remote = transmission_remote.clone();
                overrides.transmission_host = transmission_host.clone();
                overrides.transmission_auth = transmission_auth.clone();
                overrides.no_fl = no_fl.then_some(true);
                overrides.freeload_only = freeload_only.then_some(true);
            }
            Commands::Stats => {}
        }

        overrides
    }
}

pub fn print_fetch_summary(summary: &FetchSummary, verbose: bool) {
    if verbose {
        let label = match summary.fetch_type {
            FetchType::Collage => "Collage name",
            FetchType::Artist => "Artist name",
        };
        println!("{}: {}", label.cyan(), summary.name.bright_white());
        if let Some(category) = &summary.category {
            println!("{}: {}", "Category".cyan(), category);
        }
        println!("{}: {}", "Total groups".cyan(), summary.total_groups);
    }
    println!(
        "{} {} torrents stored successfully!",
        "✓".green().bold(),
        summary.stored_count.to_string().bright_white()
    );
}

pub fn print_list_result(result: &ListResult, include_all: bool) {
    if include_all {
        println!("{}", "Filters: disabled (--all)".yellow());
    } else {
        let mut skipped = Vec::new();
        if !result.plex_filtered {
            skipped.push("plex not configured");
        }
        if !result.torrent_dir_filtered {
            skipped.push("torrent_dir not configured");
        }
        if !skipped.is_empty() {
            println!(
                "{} {}",
                "Note:".yellow().bold(),
                format!("Skipping filter ({})", skipped.join(", ")).yellow()
            );
        }
    }

    if result.torrents.is_empty() {
        println!(
            "No matching torrents found ({} total in pool).",
            result.total_in_pool
        );
        return;
    }

    println!(
        "{:>8}  {:>4}  {:>4}  {:>8}  {:>9}  {:<28}  {}",
        "ID".bold(),
        "W".bold(),
        "YEAR".bold(),
        "ENC".bold(),
        "SIZE".bold(),
        "ARTIST".bold(),
        "ALBUM".bold()
    );
    println!("{}", "-".repeat(92).dimmed());

    for t in &result.torrents {
        let artist = truncate(&t.artist_names, 28);
        let album = truncate(&t.album_name, 40);
        println!(
            "{:>8}  {:>4}  {:>4}  {:>8}  {:>9}  {:<28}  {}",
            t.id.to_string().bright_white(),
            t.weight.to_string().magenta(),
            t.year,
            t.encoding,
            format_size(t.size_bytes),
            artist.bright_cyan(),
            album.bright_yellow()
        );
    }

    println!(
        "\nShowing {} of {} torrents in pool.",
        result.torrents.len().to_string().bright_white(),
        result.total_in_pool.to_string().cyan()
    );
}

pub fn print_download_event(event: &DownloadEvent) {
    match event {
        DownloadEvent::CheckingFreeload { .. } => {}
        DownloadEvent::MatchedFreeload { torrent_id } => {
            println!("{} {}", "Freeload torrent matched:".green(), torrent_id);
        }
        DownloadEvent::SkippedNonFreeload { torrent_id } => {
            println!(
                "{} {}",
                "Skipping non-freeload torrent:".yellow(),
                torrent_id
            );
        }
        DownloadEvent::Downloading { .. } => {}
        DownloadEvent::Added { .. } => {}
        DownloadEvent::Failed { torrent, error } => {
            eprintln!(
                "{} {} ({} - {}): {}",
                "✗".red().bold(),
                torrent.id,
                torrent.artist_names,
                torrent.album_name,
                error
            );
        }
    }
}

pub fn print_download_summary(summary: &DownloadSummary) {
    println!(
        "\n{} {} torrent files downloaded",
        "✓".green().bold(),
        summary.downloaded.len().to_string().bright_white()
    );
    for t in &summary.downloaded {
        println!(
            "{} | {} | {}",
            t.id.to_string().bright_white(),
            t.artist_names.bright_cyan(),
            t.album_name.bright_yellow()
        );
    }

    if !summary.failed.is_empty() {
        eprintln!(
            "\n{} {} torrents failed:",
            "✗".red().bold(),
            summary.failed.len().to_string().bright_white()
        );
        for f in &summary.failed {
            eprintln!(
                "  {} | {} | {} — {}",
                f.torrent.id, f.torrent.artist_names, f.torrent.album_name, f.error
            );
        }
    }
}

pub fn print_stats(stats: &DatabaseStats) {
    println!("\n{}", "Database Statistics".cyan().bold().underline());
    println!(
        "{}: {}",
        "Total Torrents".bold(),
        stats.total_torrents.to_string().bright_white()
    );
    println!(
        "{}: {}",
        "Unique Artists".bold(),
        stats.unique_artists.to_string().bright_white()
    );
    println!(
        "{}: {}",
        "Unique Albums".bold(),
        stats.unique_albums.to_string().bright_white()
    );

    println!("\n{}", "Format Distribution:".bold());
    for (format, count) in &stats.format_counts {
        let percentage = if stats.total_torrents > 0 {
            (*count as f64 / stats.total_torrents as f64) * 100.0
        } else {
            0.0
        };
        println!(
            "  {}: {} ({:.1}%)",
            format.bright_white(),
            count.to_string().cyan(),
            percentage
        );
    }

    if !stats.fetches.is_empty() {
        println!("\n{}", "Fetched Collages & Artists:".bold());
        for f in &stats.fetches {
            println!(
                "  {:<7} {:>7}  {} ({})",
                f.fetch_type.to_string().cyan(),
                f.id.to_string().bright_white(),
                f.name.bright_yellow(),
                f.created_at.dimmed()
            );
        }
    }
}

fn truncate(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() && max_chars > 1 {
        let prefix: String = collected.chars().take(max_chars - 1).collect();
        format!("{}…", prefix)
    } else {
        collected
    }
}
