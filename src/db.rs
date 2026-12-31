use std::path::Path;

use anyhow::{Context, Result};
use rusqlite::{Connection, params};

use crate::{
    models::{DatabaseStats, FetchRecord, FetchType, Torrent},
    tracker::GroupData,
};

pub struct Database {
    conn: Connection,
}

impl Database {
    pub fn open(db_path: &Path) -> Result<(Self, bool)> {
        let created = !db_path.exists();
        let conn = Connection::open(db_path)
            .with_context(|| format!("Failed to open database at {}", db_path.display()))?;

        conn.execute(
            r#"
            CREATE TABLE IF NOT EXISTS torrents (
                id INTEGER PRIMARY KEY,
                album_name TEXT NOT NULL,
                artist_names TEXT NOT NULL,
                year INTEGER NOT NULL,
                release_type INTEGER NOT NULL,
                media TEXT NOT NULL,
                format TEXT NOT NULL,
                encoding TEXT NOT NULL,
                file_count INTEGER NOT NULL,
                size_bytes INTEGER NOT NULL,
                weight INTEGER NOT NULL,
                created_at DATETIME DEFAULT CURRENT_TIMESTAMP
            )
            "#,
            [],
        )?;
        conn.execute(
            r#"
            CREATE TABLE IF NOT EXISTS fetches (
                id INTEGER NOT NULL,
                type INTEGER NOT NULL,
                name TEXT NOT NULL,
                created_at datetime DEFAULT CURRENT_TIMESTAMP,
                PRIMARY KEY (id, type)
            )
            "#,
            [],
        )?;

        Ok((Self { conn }, created))
    }

    pub fn store_data(&mut self, group_data: &GroupData, weight: u32) -> Result<u32> {
        let tx = self.conn.transaction()?;
        let mut stored_count = 0;

        let (fetch_id, fetch_type, fetch_name) = match group_data {
            GroupData::ArtistData(a) => (a.id, FetchType::Artist, a.name.as_str()),
            GroupData::CollageData(c) => (c.id, FetchType::Collage, c.name.as_str()),
        };

        tx.execute(
            r#"
            INSERT INTO fetches (id, type, name)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(id, type) DO UPDATE SET name = excluded.name
            "#,
            params![fetch_id, fetch_type.as_db_code(), fetch_name],
        )?;

        for group in transform_groups(group_data, weight) {
            let mut candidates: Vec<&Torrent> = group
                .iter()
                .filter(|t| t.release_type == 1)
                .filter(|t| {
                    (t.media == "CD" || t.media == "WEB")
                        && t.format == "MP3"
                        && (t.encoding == "V0 (VBR)" || t.encoding == "320")
                })
                .collect();

            candidates.sort_by_key(|t| match (t.media.as_str(), t.encoding.as_str()) {
                ("CD", "V0 (VBR)") => 0,
                ("WEB", "V0 (VBR)") => 1,
                ("CD", "320") => 2,
                ("WEB", "320") => 3,
                _ => 99,
            });

            if let Some(t) = candidates.first() {
                let changed = tx.execute(
                    r#"
                    INSERT INTO torrents (
                        id,
                        album_name,
                        artist_names,
                        year,
                        release_type,
                        media,
                        format,
                        encoding,
                        file_count,
                        weight,
                        size_bytes
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                    ON CONFLICT(id) DO UPDATE SET
                        album_name = excluded.album_name,
                        artist_names = excluded.artist_names,
                        year = excluded.year,
                        release_type = excluded.release_type,
                        media = excluded.media,
                        format = excluded.format,
                        encoding = excluded.encoding,
                        file_count = excluded.file_count,
                        size_bytes = excluded.size_bytes,
                        weight = MAX(torrents.weight, excluded.weight)
                    "#,
                    params![
                        t.id,
                        t.album_name,
                        t.artist_names,
                        t.year,
                        t.release_type,
                        t.media,
                        t.format,
                        t.encoding,
                        t.file_count,
                        t.weight,
                        t.size_bytes as i64,
                    ],
                )?;

                if changed > 0 {
                    stored_count += 1;
                }
            }
        }

        tx.commit()?;
        Ok(stored_count)
    }

    pub fn list_torrents(&self) -> Result<Vec<Torrent>> {
        let mut stmt = self.conn.prepare(
            r#"
            SELECT id, album_name, artist_names, year, release_type, media, format, encoding, file_count, weight, size_bytes
            FROM torrents
            ORDER BY weight DESC, id ASC
            "#,
        )?;

        let rows = stmt
            .query_map([], |row| {
                let size_raw: i64 = row.get("size_bytes")?;
                Ok(Torrent {
                    id: row.get("id")?,
                    album_name: row.get("album_name")?,
                    artist_names: row.get("artist_names")?,
                    year: row.get("year")?,
                    release_type: row.get("release_type")?,
                    media: row.get("media")?,
                    format: row.get("format")?,
                    encoding: row.get("encoding")?,
                    file_count: row.get("file_count")?,
                    weight: row.get("weight")?,
                    size_bytes: u64::try_from(size_raw).unwrap_or(0),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(rows)
    }

    pub fn get_stats(&self) -> Result<DatabaseStats> {
        let total_torrents: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM torrents", [], |row| row.get(0))?;

        let unique_artists: i64 = self.conn.query_row(
            "SELECT COUNT(DISTINCT artist_names) FROM torrents",
            [],
            |row| row.get(0),
        )?;

        let unique_albums: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM (SELECT DISTINCT artist_names, album_name FROM torrents)",
            [],
            |row| row.get(0),
        )?;

        let mut format_stmt = self.conn.prepare(
            "SELECT format, COUNT(*) AS count FROM torrents GROUP BY format ORDER BY count DESC",
        )?;
        let format_counts = format_stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut fetches_stmt = self.conn.prepare(
            "SELECT id, type, name, COALESCE(created_at, '') FROM fetches ORDER BY created_at DESC, id DESC",
        )?;
        let raw_fetches = fetches_stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, u32>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let fetches = raw_fetches
            .into_iter()
            .filter_map(|(id, type_code, name, created_at)| {
                let fetch_type = FetchType::from_db_code(type_code)?;
                Some(FetchRecord {
                    id,
                    fetch_type,
                    name,
                    created_at,
                })
            })
            .collect();

        Ok(DatabaseStats {
            total_torrents,
            unique_artists,
            unique_albums,
            format_counts,
            fetches,
        })
    }
}

fn transform_groups(groups: &GroupData, weight: u32) -> Vec<Vec<Torrent>> {
    match groups {
        GroupData::ArtistData(artist) => artist
            .torrent_groups
            .iter()
            .map(|g| {
                g.torrents
                    .iter()
                    .map(|t| Torrent {
                        id: t.torrent_id,
                        album_name: g.name.clone(),
                        artist_names: artist.name.clone(),
                        year: g.year,
                        release_type: g.release_type,
                        media: t.media.clone(),
                        format: t.format.clone(),
                        encoding: t.encoding.clone(),
                        file_count: t.file_count,
                        size_bytes: t.size,
                        weight,
                    })
                    .collect()
            })
            .collect(),
        GroupData::CollageData(collage) => collage
            .torrent_groups
            .iter()
            .map(|g| {
                let artist_names = g
                    .music_info
                    .artists
                    .iter()
                    .map(|a| a.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                g.torrents
                    .iter()
                    .map(|t| Torrent {
                        id: t.torrent_id,
                        album_name: g.name.clone(),
                        artist_names: artist_names.clone(),
                        year: g.year,
                        release_type: g.release_type,
                        media: t.media.clone(),
                        format: t.format.clone(),
                        encoding: t.encoding.clone(),
                        file_count: t.file_count,
                        size_bytes: t.size,
                        weight,
                    })
                    .collect()
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };

    use crate::tracker::{
        Artist, ArtistData, CollageData, MusicInfo, TorrentApi, TorrentGroupArtist,
        TorrentGroupCollage,
    };

    use super::*;

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_db_path(label: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "redman_db_test_{}_{}_{}.db",
            std::process::id(),
            label,
            n
        ))
    }

    fn mp3_v0(id: u32, media: &str) -> TorrentApi {
        TorrentApi {
            torrent_id: id,
            media: media.to_string(),
            format: "MP3".to_string(),
            encoding: "V0 (VBR)".to_string(),
            file_count: 10,
            size: 60_000_000,
        }
    }

    #[test]
    fn stores_preserves_literal_entities_max_weight_and_tracks_fetches() {
        let path = temp_db_path("store_and_stats");
        let (mut db, created) = Database::open(&path).unwrap();
        assert!(created);

        let collage = GroupData::CollageData(CollageData {
            id: 10,
            name: "Best & Brightest".to_string(),
            collage_category_name: "Personal".to_string(),
            pages: Some(1),
            torrent_groups: vec![
                TorrentGroupCollage {
                    name: "Hits \"Vol. 1\"".to_string(),
                    year: 2001,
                    release_type: 1,
                    music_info: MusicInfo {
                        artists: vec![Artist {
                            name: "Hall & Oates".to_string(),
                        }],
                    },
                    torrents: vec![mp3_v0(100, "WEB"), mp3_v0(101, "CD")],
                },
                TorrentGroupCollage {
                    name: "Self Titled".to_string(),
                    year: 2002,
                    release_type: 1,
                    music_info: MusicInfo {
                        artists: vec![Artist {
                            name: "Band A".to_string(),
                        }],
                    },
                    torrents: vec![mp3_v0(200, "CD")],
                },
            ],
        });

        let count = db.store_data(&collage, 20).unwrap();
        assert_eq!(count, 2);

        let lower_weight_refetch = GroupData::CollageData(CollageData {
            id: 10,
            name: "Best &amp; Literal".to_string(),
            collage_category_name: "Personal".to_string(),
            pages: Some(1),
            torrent_groups: vec![TorrentGroupCollage {
                name: "Hits \"Vol. 1\"".to_string(),
                year: 2001,
                release_type: 1,
                music_info: MusicInfo {
                    artists: vec![Artist {
                        name: "Hall & Oates".to_string(),
                    }],
                },
                torrents: vec![mp3_v0(101, "CD")],
            }],
        });
        db.store_data(&lower_weight_refetch, 5).unwrap();

        let artist = GroupData::ArtistData(ArtistData {
            id: 20,
            name: "Band B & Friends".to_string(),
            torrent_groups: vec![TorrentGroupArtist {
                name: "Self Titled".to_string(),
                year: 2005,
                release_type: 1,
                torrents: vec![mp3_v0(300, "WEB")],
            }],
        });
        db.store_data(&artist, 30).unwrap();

        let torrents = db.list_torrents().unwrap();
        assert_eq!(torrents.len(), 3);
        assert_eq!(torrents[0].id, 300);
        assert_eq!(torrents[0].weight, 30);
        assert_eq!(torrents[0].artist_names, "Band B & Friends");

        let hall = torrents.iter().find(|t| t.id == 101).unwrap();
        assert_eq!(hall.weight, 20);
        assert_eq!(hall.artist_names, "Hall & Oates");
        assert_eq!(hall.album_name, "Hits \"Vol. 1\"");

        let stats = db.get_stats().unwrap();
        assert_eq!(stats.total_torrents, 3);
        assert_eq!(stats.unique_artists, 3);
        assert_eq!(stats.unique_albums, 3);
        assert_eq!(stats.fetches.len(), 2);
        let collage_fetch = stats
            .fetches
            .iter()
            .find(|f| f.fetch_type == FetchType::Collage && f.id == 10)
            .unwrap();
        assert_eq!(collage_fetch.name, "Best &amp; Literal");

        let _ = fs::remove_file(&path);
    }
}
