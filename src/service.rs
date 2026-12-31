use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use anyhow::{Result, anyhow};

use crate::{
    config::AppConfig,
    db::Database,
    filter::{
        filter_by_search, filter_not_in_torrent_dir, load_torrent_dir_ids,
        order_by_weight_shuffled, sort_torrents,
    },
    models::{
        DatabaseStats, DownloadEvent, DownloadFailure, DownloadOptions, DownloadSummary,
        FetchSummary, FetchType, ListOptions, ListResult, Torrent,
    },
    plex::{filter_not_in_plex, load_plex_albums},
    tracker::{GroupData, TrackerClient},
    transmission::TransmissionClient,
};

#[derive(Clone)]
pub struct RedmanService {
    config: AppConfig,
}

impl RedmanService {
    pub fn new(config: AppConfig) -> Self {
        Self { config }
    }

    pub fn config(&self) -> &AppConfig {
        &self.config
    }

    pub fn list_torrents(&self, opts: &ListOptions) -> Result<ListResult> {
        let pool_path = self.config.require_pool()?;
        let (db, _) = Database::open(pool_path)?;
        let mut torrents = db.list_torrents()?;
        let total_in_pool = torrents.len();

        let mut plex_filtered = false;
        let mut torrent_dir_filtered = false;

        if !opts.include_all {
            if let Some(plex_path) = self.config.plex.as_deref() {
                let plex_albums = load_plex_albums(plex_path)?;
                torrents = filter_not_in_plex(torrents, &plex_albums);
                plex_filtered = true;
            }
            if let Some(torrent_dir) = self.config.torrent_dir.as_deref() {
                let existing_ids = load_torrent_dir_ids(torrent_dir)?;
                torrents = filter_not_in_torrent_dir(torrents, &existing_ids);
                torrent_dir_filtered = true;
            }
        }

        if let Some(query) = opts.search.as_deref() {
            torrents = filter_by_search(torrents, query);
        }

        sort_torrents(&mut torrents, opts.sort);

        if let Some(limit) = opts.limit {
            torrents.truncate(limit);
        }

        Ok(ListResult {
            torrents,
            total_in_pool,
            plex_filtered,
            torrent_dir_filtered,
        })
    }

    pub async fn fetch(&self, fetch_type: FetchType, id: u32, weight: u32) -> Result<FetchSummary> {
        let pool_path = self.config.require_pool()?;
        let tracker = self.tracker_client()?;
        let group_data = tracker.fetch_group(fetch_type, id).await?;

        let (name, category, total_groups) = match &group_data {
            GroupData::CollageData(c) => (
                c.name.clone(),
                Some(c.collage_category_name.clone()),
                c.torrent_groups.len(),
            ),
            GroupData::ArtistData(a) => (a.name.clone(), None, a.torrent_groups.len()),
        };

        let (mut db, _) = Database::open(pool_path)?;
        let stored_count = db.store_data(&group_data, weight)?;

        Ok(FetchSummary {
            fetch_type,
            id,
            name,
            category,
            total_groups,
            stored_count,
        })
    }

    pub fn stats(&self) -> Result<DatabaseStats> {
        let pool_path = self.config.require_pool()?;
        let (db, _) = Database::open(pool_path)?;
        db.get_stats()
    }

    pub async fn download_batch<F: FnMut(DownloadEvent)>(
        &self,
        opts: &DownloadOptions,
        mut on_event: F,
    ) -> Result<DownloadSummary> {
        let (pool_path, plex_path, torrent_dir, download_dir) =
            self.config.require_download_paths()?;
        let tracker = self.tracker_client()?;
        let transmission =
            TransmissionClient::new(self.config.transmission_config(download_dir.to_path_buf()));

        let (db, _) = Database::open(pool_path)?;
        let torrents = db.list_torrents()?;
        let plex_albums = load_plex_albums(plex_path)?;
        let torrents = filter_not_in_plex(torrents, &plex_albums);
        let existing_ids = load_torrent_dir_ids(torrent_dir)?;
        let torrents = filter_not_in_torrent_dir(torrents, &existing_ids);
        let ordered = order_by_weight_shuffled(torrents, &mut rand::rng());

        let selected = if opts.freeload_only {
            let mut chosen = Vec::with_capacity(opts.number);
            for torrent in ordered {
                if chosen.len() >= opts.number {
                    break;
                }
                on_event(DownloadEvent::CheckingFreeload {
                    torrent_id: torrent.id,
                });
                if tracker.is_freeload(torrent.id).await? {
                    on_event(DownloadEvent::MatchedFreeload {
                        torrent_id: torrent.id,
                    });
                    chosen.push(torrent);
                } else {
                    on_event(DownloadEvent::SkippedNonFreeload {
                        torrent_id: torrent.id,
                    });
                }
            }
            chosen
        } else {
            ordered.into_iter().take(opts.number).collect()
        };

        let effective_use_fl = opts.use_fl && !opts.freeload_only;
        Ok(download_torrents(
            &tracker,
            &transmission,
            torrent_dir,
            selected,
            effective_use_fl,
            &mut on_event,
        )
        .await)
    }

    pub async fn download_by_ids<F: FnMut(DownloadEvent)>(
        &self,
        ids: &[u32],
        use_fl: bool,
        mut on_event: F,
    ) -> Result<DownloadSummary> {
        let (pool_path, torrent_dir, download_dir) = self.config.require_transfer_dirs()?;
        let tracker = self.tracker_client()?;
        let transmission =
            TransmissionClient::new(self.config.transmission_config(download_dir.to_path_buf()));

        let (db, _) = Database::open(pool_path)?;
        let by_id: HashMap<u32, Torrent> =
            db.list_torrents()?.into_iter().map(|t| (t.id, t)).collect();

        let mut seen = HashSet::new();
        let mut selected = Vec::with_capacity(ids.len());
        for &id in ids {
            if !seen.insert(id) {
                continue;
            }
            let torrent = by_id
                .get(&id)
                .cloned()
                .ok_or_else(|| anyhow!("Torrent {} not found in pool database", id))?;
            selected.push(torrent);
        }

        Ok(download_torrents(
            &tracker,
            &transmission,
            torrent_dir,
            selected,
            use_fl,
            &mut on_event,
        )
        .await)
    }

    fn tracker_client(&self) -> Result<TrackerClient> {
        let base_url = self.config.base_url_parsed()?;
        let api_key = self.config.require_api_key()?.to_string();
        TrackerClient::new(base_url, api_key)
    }
}

async fn download_torrents<F: FnMut(DownloadEvent)>(
    tracker: &TrackerClient,
    transmission: &TransmissionClient,
    torrent_dir: &Path,
    torrents: Vec<Torrent>,
    use_fl: bool,
    on_event: &mut F,
) -> DownloadSummary {
    let mut summary = DownloadSummary::default();

    for torrent in torrents {
        on_event(DownloadEvent::Downloading {
            torrent: torrent.clone(),
        });
        let result = match tracker
            .download_torrent_file(torrent.id, torrent_dir, use_fl)
            .await
        {
            Ok(path) => transmission.add_torrent(&path).await,
            Err(err) => Err(err),
        };

        match result {
            Ok(()) => {
                on_event(DownloadEvent::Added {
                    torrent: torrent.clone(),
                });
                summary.downloaded.push(torrent);
            }
            Err(err) => {
                let error = err.to_string();
                on_event(DownloadEvent::Failed {
                    torrent: torrent.clone(),
                    error: error.clone(),
                });
                summary.failed.push(DownloadFailure { torrent, error });
            }
        }
    }

    summary
}

#[cfg(test)]
mod tests {
    use std::{
        fs::{self, File},
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };

    use crate::{
        config::{CliOverrides, EnvConfig},
        models::SortField,
        tracker::{ArtistData, TorrentApi, TorrentGroupArtist},
    };

    use super::*;

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "redman_service_test_{}_{}_{}",
            std::process::id(),
            label,
            n
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn list_torrents_handles_unset_and_configured_filters() {
        let dir = temp_dir("list");
        let pool_path = dir.join("pool.db");
        let torrent_dir = dir.join("torrents");
        fs::create_dir_all(&torrent_dir).unwrap();

        let (mut db, _) = Database::open(&pool_path).unwrap();
        let data = GroupData::ArtistData(ArtistData {
            id: 1,
            name: "Boards of Canada".to_string(),
            torrent_groups: vec![
                TorrentGroupArtist {
                    name: "Geogaddi".to_string(),
                    year: 2002,
                    release_type: 1,
                    torrents: vec![TorrentApi {
                        torrent_id: 1001,
                        media: "CD".to_string(),
                        format: "MP3".to_string(),
                        encoding: "V0 (VBR)".to_string(),
                        file_count: 23,
                        size: 90_000_000,
                    }],
                },
                TorrentGroupArtist {
                    name: "Music Has the Right to Children".to_string(),
                    year: 1998,
                    release_type: 1,
                    torrents: vec![TorrentApi {
                        torrent_id: 1002,
                        media: "CD".to_string(),
                        format: "MP3".to_string(),
                        encoding: "V0 (VBR)".to_string(),
                        file_count: 17,
                        size: 80_000_000,
                    }],
                },
            ],
        });
        db.store_data(&data, 15).unwrap();
        drop(db);

        File::create(torrent_dir.join("Boards of Canada - Geogaddi-1001.torrent")).unwrap();

        let cfg_no_filters = AppConfig::load_with_env(
            &CliOverrides {
                pool: Some(pool_path.clone()),
                ..Default::default()
            },
            &EnvConfig::default(),
        )
        .unwrap();
        let service_no_filters = RedmanService::new(cfg_no_filters);
        let res = service_no_filters
            .list_torrents(&ListOptions {
                include_all: false,
                sort: SortField::Year,
                limit: None,
                search: None,
            })
            .unwrap();
        assert_eq!(res.total_in_pool, 2);
        assert_eq!(res.torrents.len(), 2);
        assert!(!res.plex_filtered);
        assert!(!res.torrent_dir_filtered);

        let cfg_with_dir = AppConfig::load_with_env(
            &CliOverrides {
                pool: Some(pool_path),
                torrent_dir: Some(torrent_dir),
                ..Default::default()
            },
            &EnvConfig::default(),
        )
        .unwrap();
        let service_with_dir = RedmanService::new(cfg_with_dir);
        let filtered = service_with_dir
            .list_torrents(&ListOptions::default())
            .unwrap();
        assert_eq!(filtered.torrents.len(), 1);
        assert_eq!(filtered.torrents[0].id, 1002);
        assert!(!filtered.plex_filtered);
        assert!(filtered.torrent_dir_filtered);

        let all = service_with_dir
            .list_torrents(&ListOptions {
                include_all: true,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(all.torrents.len(), 2);
        assert!(!all.torrent_dir_filtered);

        let _ = fs::remove_dir_all(&dir);
    }
}
