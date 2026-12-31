use std::fmt;

use clap::ValueEnum;

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum FetchType {
    Collage,
    Artist,
}

impl FetchType {
    pub fn as_db_code(self) -> i64 {
        match self {
            FetchType::Artist => 0,
            FetchType::Collage => 1,
        }
    }

    pub fn from_db_code(code: i64) -> Option<Self> {
        match code {
            0 => Some(FetchType::Artist),
            1 => Some(FetchType::Collage),
            _ => None,
        }
    }
}

impl fmt::Display for FetchType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FetchType::Collage => write!(f, "collage"),
            FetchType::Artist => write!(f, "artist"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Torrent {
    pub id: u32,
    pub album_name: String,
    pub artist_names: String,
    pub year: u32,
    pub release_type: u32,
    pub media: String,
    pub format: String,
    pub encoding: String,
    pub file_count: u32,
    pub size_bytes: u64,
    pub weight: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchRecord {
    pub id: u32,
    pub fetch_type: FetchType,
    pub name: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabaseStats {
    pub total_torrents: i64,
    pub unique_artists: i64,
    pub unique_albums: i64,
    pub format_counts: Vec<(String, i64)>,
    pub fetches: Vec<FetchRecord>,
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SortField {
    #[default]
    Weight,
    Artist,
    Album,
    Year,
    Size,
}

impl SortField {
    pub fn next(self) -> Self {
        match self {
            SortField::Weight => SortField::Artist,
            SortField::Artist => SortField::Album,
            SortField::Album => SortField::Year,
            SortField::Year => SortField::Size,
            SortField::Size => SortField::Weight,
        }
    }
}

impl fmt::Display for SortField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SortField::Weight => write!(f, "weight"),
            SortField::Artist => write!(f, "artist"),
            SortField::Album => write!(f, "album"),
            SortField::Year => write!(f, "year"),
            SortField::Size => write!(f, "size"),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ListOptions {
    pub include_all: bool,
    pub sort: SortField,
    pub limit: Option<usize>,
    pub search: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ListResult {
    pub torrents: Vec<Torrent>,
    pub total_in_pool: usize,
    pub plex_filtered: bool,
    pub torrent_dir_filtered: bool,
}

#[derive(Debug, Clone)]
pub struct FetchSummary {
    pub fetch_type: FetchType,
    pub id: u32,
    pub name: String,
    pub category: Option<String>,
    pub total_groups: usize,
    pub stored_count: u32,
}

#[derive(Debug, Clone)]
pub struct DownloadOptions {
    pub number: usize,
    pub use_fl: bool,
    pub freeload_only: bool,
}

#[derive(Debug, Clone)]
pub enum DownloadEvent {
    CheckingFreeload { torrent_id: u32 },
    MatchedFreeload { torrent_id: u32 },
    SkippedNonFreeload { torrent_id: u32 },
    Downloading { torrent: Torrent },
    Added { torrent: Torrent },
    Failed { torrent: Torrent, error: String },
}

#[derive(Debug, Clone)]
pub struct DownloadFailure {
    pub torrent: Torrent,
    pub error: String,
}

#[derive(Debug, Clone, Default)]
pub struct DownloadSummary {
    pub downloaded: Vec<Torrent>,
    pub failed: Vec<DownloadFailure>,
}

pub fn format_size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.1} KiB", b / KIB)
    } else {
        format!("{} B", bytes)
    }
}
