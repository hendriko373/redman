use std::collections::HashSet;

use ratatui::widgets::TableState;
use redman::{
    AppConfig, DatabaseStats, DownloadEvent, DownloadSummary, FetchSummary, FetchType, ListResult,
    SortField, Torrent,
    filter::{filter_by_search, sort_torrents},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Undownloaded,
    Fetch,
    Stats,
}

impl Tab {
    pub fn index(self) -> usize {
        match self {
            Tab::Undownloaded => 0,
            Tab::Fetch => 1,
            Tab::Stats => 2,
        }
    }

    pub fn next(self) -> Self {
        match self {
            Tab::Undownloaded => Tab::Fetch,
            Tab::Fetch => Tab::Stats,
            Tab::Stats => Tab::Undownloaded,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Tab::Undownloaded => Tab::Stats,
            Tab::Fetch => Tab::Undownloaded,
            Tab::Stats => Tab::Fetch,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputMode {
    Normal,
    Search,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchField {
    Type,
    Id,
    Weight,
    Submit,
}

impl FetchField {
    pub fn next(self) -> Self {
        match self {
            FetchField::Type => FetchField::Id,
            FetchField::Id => FetchField::Weight,
            FetchField::Weight => FetchField::Submit,
            FetchField::Submit => FetchField::Type,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            FetchField::Type => FetchField::Submit,
            FetchField::Id => FetchField::Type,
            FetchField::Weight => FetchField::Id,
            FetchField::Submit => FetchField::Weight,
        }
    }
}

#[derive(Debug)]
pub enum AppMessage {
    ListLoaded {
        result: Result<ListResult, String>,
        preserve_status: bool,
    },
    StatsLoaded(Result<DatabaseStats, String>),
    FetchFinished(Result<FetchSummary, String>),
    DownloadProgress(DownloadEvent),
    DownloadFinished(Result<DownloadSummary, String>),
}

pub struct App {
    pub tab: Tab,
    pub input_mode: InputMode,
    pub should_quit: bool,
    pub busy: bool,
    pub status: String,
    pub is_error: bool,

    raw_torrents: Vec<Torrent>,
    pub visible_torrents: Vec<Torrent>,
    pub total_in_pool: usize,
    pub plex_filtered: bool,
    pub torrent_dir_filtered: bool,
    pub include_all: bool,
    pub sort: SortField,
    pub search_query: String,
    pub table_state: TableState,
    pub selected_ids: HashSet<u32>,

    pub use_fl: bool,
    pub freeload_only: bool,
    pub batch_number: usize,

    pub fetch_type: FetchType,
    pub fetch_id: String,
    pub fetch_weight: String,
    pub fetch_field: FetchField,
    pub last_fetch_result: Option<String>,

    pub stats: Option<DatabaseStats>,
    pub fetches_state: TableState,
}

impl App {
    pub fn new(config: &AppConfig) -> Self {
        Self {
            tab: Tab::Undownloaded,
            input_mode: InputMode::Normal,
            should_quit: false,
            busy: false,
            status: "Loading torrents...".to_string(),
            is_error: false,

            raw_torrents: Vec::new(),
            visible_torrents: Vec::new(),
            total_in_pool: 0,
            plex_filtered: false,
            torrent_dir_filtered: false,
            include_all: false,
            sort: SortField::Weight,
            search_query: String::new(),
            table_state: TableState::default(),
            selected_ids: HashSet::new(),

            use_fl: !config.no_fl,
            freeload_only: config.freeload_only,
            batch_number: config.number,

            fetch_type: FetchType::Collage,
            fetch_id: String::new(),
            fetch_weight: config.weight.to_string(),
            fetch_field: FetchField::Id,
            last_fetch_result: None,

            stats: None,
            fetches_state: TableState::default(),
        }
    }

    pub fn set_status(&mut self, msg: impl Into<String>, is_error: bool) {
        self.status = msg.into();
        self.is_error = is_error;
    }

    pub fn refresh_view(&mut self) {
        let mut items = filter_by_search(self.raw_torrents.clone(), &self.search_query);
        sort_torrents(&mut items, self.sort);
        self.visible_torrents = items;

        let valid_ids: HashSet<u32> = self.raw_torrents.iter().map(|t| t.id).collect();
        self.selected_ids.retain(|id| valid_ids.contains(id));

        if self.visible_torrents.is_empty() {
            self.table_state.select(None);
        } else {
            let clamped = self
                .table_state
                .selected()
                .unwrap_or(0)
                .min(self.visible_torrents.len() - 1);
            self.table_state.select(Some(clamped));
        }
    }

    pub fn apply_message(&mut self, msg: AppMessage) -> bool {
        match msg {
            AppMessage::ListLoaded {
                result: Ok(result),
                preserve_status,
            } => {
                self.raw_torrents = result.torrents;
                self.total_in_pool = result.total_in_pool;
                self.plex_filtered = result.plex_filtered;
                self.torrent_dir_filtered = result.torrent_dir_filtered;
                self.refresh_view();
                if !preserve_status && !self.busy {
                    self.set_status(
                        format!(
                            "Loaded {} torrents ({} in pool)",
                            self.visible_torrents.len(),
                            self.total_in_pool
                        ),
                        false,
                    );
                }
                false
            }
            AppMessage::ListLoaded {
                result: Err(err), ..
            } => {
                self.set_status(format!("Failed to load torrents: {}", err), true);
                false
            }
            AppMessage::StatsLoaded(Ok(stats)) => {
                let len = stats.fetches.len();
                self.stats = Some(stats);
                if len == 0 {
                    self.fetches_state.select(None);
                } else {
                    let clamped = self.fetches_state.selected().unwrap_or(0).min(len - 1);
                    self.fetches_state.select(Some(clamped));
                }
                false
            }
            AppMessage::StatsLoaded(Err(err)) => {
                self.set_status(format!("Failed to load stats: {}", err), true);
                false
            }
            AppMessage::FetchFinished(Ok(summary)) => {
                self.busy = false;
                let msg = format!(
                    "Fetched {} {} ({}): {} torrent(s) stored from {} group(s)",
                    summary.fetch_type,
                    summary.id,
                    summary.name,
                    summary.stored_count,
                    summary.total_groups
                );
                self.last_fetch_result = Some(msg.clone());
                self.set_status(msg, false);
                true
            }
            AppMessage::FetchFinished(Err(err)) => {
                self.busy = false;
                let msg = format!("Fetch failed: {}", err);
                self.last_fetch_result = Some(msg.clone());
                self.set_status(msg, true);
                false
            }
            AppMessage::DownloadProgress(event) => {
                let is_error = matches!(event, DownloadEvent::Failed { .. });
                let msg = match event {
                    DownloadEvent::CheckingFreeload { torrent_id } => {
                        format!("Checking freeload status for torrent {}...", torrent_id)
                    }
                    DownloadEvent::MatchedFreeload { torrent_id } => {
                        format!("Matched freeload torrent {}", torrent_id)
                    }
                    DownloadEvent::SkippedNonFreeload { torrent_id } => {
                        format!("Skipped non-freeload torrent {}", torrent_id)
                    }
                    DownloadEvent::Downloading { torrent } => {
                        format!(
                            "Downloading {} ({} - {})...",
                            torrent.id, torrent.artist_names, torrent.album_name
                        )
                    }
                    DownloadEvent::Added { torrent } => {
                        format!(
                            "Added {} ({} - {}) to Transmission",
                            torrent.id, torrent.artist_names, torrent.album_name
                        )
                    }
                    DownloadEvent::Failed { torrent, error } => {
                        format!("Failed {} ({}): {}", torrent.id, torrent.album_name, error)
                    }
                };
                self.set_status(msg, is_error);
                false
            }
            AppMessage::DownloadFinished(Ok(summary)) => {
                self.busy = false;
                for downloaded in &summary.downloaded {
                    self.selected_ids.remove(&downloaded.id);
                }
                if summary.failed.is_empty() {
                    self.set_status(
                        format!(
                            "Downloaded and added {} torrent(s)",
                            summary.downloaded.len()
                        ),
                        false,
                    );
                } else {
                    let first_err = summary
                        .failed
                        .first()
                        .map(|f| f.error.as_str())
                        .unwrap_or("unknown error");
                    self.set_status(
                        format!(
                            "Downloaded {}, failed {} ({})",
                            summary.downloaded.len(),
                            summary.failed.len(),
                            first_err
                        ),
                        true,
                    );
                }
                true
            }
            AppMessage::DownloadFinished(Err(err)) => {
                self.busy = false;
                self.set_status(format!("Download error: {}", err), true);
                false
            }
        }
    }

    pub fn move_table_selection(&mut self, delta: isize) {
        let len = match self.tab {
            Tab::Undownloaded => self.visible_torrents.len(),
            Tab::Stats => self.stats.as_ref().map_or(0, |s| s.fetches.len()),
            Tab::Fetch => return,
        };
        if len == 0 {
            return;
        }
        let state = match self.tab {
            Tab::Undownloaded => &mut self.table_state,
            Tab::Stats => &mut self.fetches_state,
            Tab::Fetch => return,
        };
        let current = state.selected().unwrap_or(0) as isize;
        let next = (current + delta).clamp(0, (len - 1) as isize) as usize;
        state.select(Some(next));
    }

    pub fn select_first(&mut self) {
        match self.tab {
            Tab::Undownloaded if !self.visible_torrents.is_empty() => {
                self.table_state.select(Some(0));
            }
            Tab::Stats if self.stats.as_ref().is_some_and(|s| !s.fetches.is_empty()) => {
                self.fetches_state.select(Some(0));
            }
            _ => {}
        }
    }

    pub fn select_last(&mut self) {
        match self.tab {
            Tab::Undownloaded if !self.visible_torrents.is_empty() => {
                self.table_state
                    .select(Some(self.visible_torrents.len() - 1));
            }
            Tab::Stats => {
                if let Some(stats) = &self.stats
                    && !stats.fetches.is_empty()
                {
                    self.fetches_state.select(Some(stats.fetches.len() - 1));
                }
            }
            _ => {}
        }
    }

    pub fn toggle_current_selection(&mut self) {
        if let Some(idx) = self.table_state.selected()
            && let Some(torrent) = self.visible_torrents.get(idx)
            && !self.selected_ids.remove(&torrent.id)
        {
            self.selected_ids.insert(torrent.id);
        }
    }

    pub fn selected_or_highlighted_ids(&self) -> Vec<u32> {
        if !self.selected_ids.is_empty() {
            let mut ids: Vec<u32> = self
                .visible_torrents
                .iter()
                .filter(|t| self.selected_ids.contains(&t.id))
                .map(|t| t.id)
                .collect();
            for &id in &self.selected_ids {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            return ids;
        }
        self.table_state
            .selected()
            .and_then(|idx| self.visible_torrents.get(idx))
            .map(|t| vec![t.id])
            .unwrap_or_default()
    }

    pub fn toggle_fetch_type(&mut self) {
        self.fetch_type = match self.fetch_type {
            FetchType::Collage => FetchType::Artist,
            FetchType::Artist => FetchType::Collage,
        };
    }

    pub fn parse_fetch_form(&self) -> Result<(FetchType, u32, u32), String> {
        let id = self
            .fetch_id
            .trim()
            .parse::<u32>()
            .map_err(|_| "Enter a valid numeric collage/artist ID".to_string())?;
        let weight = self
            .fetch_weight
            .trim()
            .parse::<u32>()
            .map_err(|_| "Enter a valid numeric weight".to_string())?;
        Ok((self.fetch_type, id, weight))
    }
}

#[cfg(test)]
mod tests {
    use redman::{CliOverrides, DownloadFailure, config::EnvConfig};

    use super::*;

    fn sample_torrent(id: u32) -> Torrent {
        Torrent {
            id,
            album_name: "Album".to_string(),
            artist_names: "Artist".to_string(),
            year: 2020,
            release_type: 1,
            media: "CD".to_string(),
            format: "MP3".to_string(),
            encoding: "V0 (VBR)".to_string(),
            file_count: 10,
            size_bytes: 50_000_000,
            weight: 10,
        }
    }

    #[test]
    fn silent_reload_preserves_download_failure_status_and_marks_failed_progress_as_error() {
        let cfg =
            AppConfig::load_with_env(&CliOverrides::default(), &EnvConfig::default()).unwrap();
        let mut app = App::new(&cfg);

        app.apply_message(AppMessage::DownloadProgress(DownloadEvent::Failed {
            torrent: sample_torrent(42),
            error: "boom".to_string(),
        }));
        assert!(app.is_error);
        assert!(app.status.contains("boom"));

        let should_reload = app.apply_message(AppMessage::DownloadFinished(Ok(DownloadSummary {
            downloaded: vec![],
            failed: vec![DownloadFailure {
                torrent: sample_torrent(42),
                error: "disk full".to_string(),
            }],
        })));
        assert!(should_reload);
        assert!(app.is_error);
        assert!(app.status.contains("disk full"));

        app.apply_message(AppMessage::ListLoaded {
            result: Ok(ListResult {
                torrents: vec![sample_torrent(42)],
                total_in_pool: 1,
                plex_filtered: false,
                torrent_dir_filtered: false,
            }),
            preserve_status: true,
        });
        assert!(app.is_error);
        assert!(app.status.contains("disk full"));
    }
}
