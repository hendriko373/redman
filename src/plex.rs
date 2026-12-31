use std::{collections::HashSet, path::Path};

use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags};

use crate::models::Torrent;

pub fn normalize_key(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub fn load_plex_albums(db_path: &Path) -> Result<HashSet<(String, String)>> {
    let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("Failed to open Plex database at {}", db_path.display()))?;
    let mut stmt = conn.prepare(
        r#"
        SELECT DISTINCT b.title AS album, c.title AS artist
        FROM metadata_items a
        JOIN metadata_items b ON a.parent_id = b.id
        JOIN metadata_items c ON b.parent_id = c.id
        WHERE b.metadata_type = 9
          AND c.metadata_type = 8
          AND b.title IS NOT NULL
          AND c.title IS NOT NULL
        "#,
    )?;

    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>("artist")?,
                row.get::<_, String>("album")?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut albums = HashSet::with_capacity(rows.len());
    for (artist, album) in rows {
        let norm_artist = normalize_key(&artist);
        let norm_album = normalize_key(&album);
        if !norm_artist.is_empty() && !norm_album.is_empty() {
            albums.insert((norm_artist, norm_album));
        }
    }

    Ok(albums)
}

pub fn filter_not_in_plex(
    torrents: Vec<Torrent>,
    plex_albums: &HashSet<(String, String)>,
) -> Vec<Torrent> {
    torrents
        .into_iter()
        .filter(|t| {
            let artist = normalize_key(&t.artist_names);
            let album = normalize_key(&t.album_name);
            if artist.is_empty() || album.is_empty() {
                return true;
            }
            !plex_albums.contains(&(artist, album))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };

    use super::*;

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_db_path(label: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "redman_plex_test_{}_{}_{}.db",
            std::process::id(),
            label,
            n
        ))
    }

    fn sample_torrent(id: u32, artist: &str, album: &str) -> Torrent {
        Torrent {
            id,
            album_name: album.to_string(),
            artist_names: artist.to_string(),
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
    fn normalize_key_preserves_unicode_and_strips_punctuation() {
        assert_eq!(normalize_key("Björk"), "björk");
        assert_eq!(
            normalize_key("青葉市子 (Ichiko Aoba)"),
            "青葉市子ichikoaoba"
        );
        assert_eq!(normalize_key("AC/DC — Back in Black!"), "acdcbackinblack");
        assert_eq!(normalize_key("!!! ???"), "");
    }

    #[test]
    fn loads_plex_albums_and_filters_unicode_and_empty_keys_safely() {
        let path = temp_db_path("albums");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            r#"
            CREATE TABLE metadata_items (
                id INTEGER PRIMARY KEY,
                parent_id INTEGER,
                metadata_type INTEGER NOT NULL,
                title TEXT
            );
            INSERT INTO metadata_items (id, parent_id, metadata_type, title) VALUES
                (1, NULL, 8, 'Björk'),
                (2, 1, 9, 'Homogenic'),
                (3, 2, 10, 'Hunter'),
                (4, NULL, 8, '青葉市子'),
                (5, 4, 9, 'アダンの風'),
                (6, 5, 10, 'Track 1'),
                (7, NULL, 8, '!!!'),
                (8, 7, 9, '???'),
                (9, 8, 10, 'Noise'),
                (10, NULL, 8, NULL),
                (11, 10, 9, 'Untitled'),
                (12, 11, 10, 'Track'),
                (13, NULL, 8, 'Some Artist'),
                (14, 13, 9, NULL),
                (15, 14, 10, 'Track');
            "#,
        )
        .unwrap();
        drop(conn);

        let albums = load_plex_albums(&path).unwrap();
        assert_eq!(albums.len(), 2);
        assert!(albums.contains(&("björk".to_string(), "homogenic".to_string())));
        assert!(albums.contains(&("青葉市子".to_string(), "アダンの風".to_string())));

        let torrents = vec![
            sample_torrent(1, "Björk", "Homogenic"),
            sample_torrent(2, "青葉市子", "アダンの風"),
            sample_torrent(3, "!!!", "???"),
            sample_torrent(4, "Radiohead", "Kid A"),
        ];

        let filtered = filter_not_in_plex(torrents, &albums);
        let ids: Vec<u32> = filtered.iter().map(|t| t.id).collect();
        assert_eq!(ids, vec![3, 4]);

        let _ = fs::remove_file(&path);
    }
}
