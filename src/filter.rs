use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::Path,
};

use anyhow::{Context, Result};
use rand::{Rng, seq::SliceRandom};

use crate::models::{SortField, Torrent};

pub fn load_torrent_dir_ids(torrent_dir: &Path) -> Result<HashSet<u32>> {
    let entries = fs::read_dir(torrent_dir)
        .with_context(|| format!("Failed to read torrent directory {}", torrent_dir.display()))?;

    let mut ids = HashSet::new();
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let is_torrent = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("torrent"));
        if !is_torrent {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let digits: String = stem
            .chars()
            .rev()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        if let Ok(id) = digits.parse::<u32>() {
            ids.insert(id);
        }
    }

    Ok(ids)
}

pub fn filter_not_in_torrent_dir(
    torrents: Vec<Torrent>,
    existing_ids: &HashSet<u32>,
) -> Vec<Torrent> {
    torrents
        .into_iter()
        .filter(|t| !existing_ids.contains(&t.id))
        .collect()
}

pub fn order_by_weight_shuffled(torrents: Vec<Torrent>, rng: &mut impl Rng) -> Vec<Torrent> {
    let mut buckets: BTreeMap<u32, Vec<Torrent>> = BTreeMap::new();
    for torrent in torrents {
        buckets.entry(torrent.weight).or_default().push(torrent);
    }

    let mut ordered = Vec::new();
    for (_, mut group) in buckets.into_iter().rev() {
        group.shuffle(rng);
        ordered.extend(group);
    }
    ordered
}

pub fn sort_torrents(torrents: &mut [Torrent], sort: SortField) {
    match sort {
        SortField::Weight => torrents.sort_by(|a, b| {
            b.weight
                .cmp(&a.weight)
                .then_with(|| {
                    a.artist_names
                        .to_lowercase()
                        .cmp(&b.artist_names.to_lowercase())
                })
                .then_with(|| {
                    a.album_name
                        .to_lowercase()
                        .cmp(&b.album_name.to_lowercase())
                })
                .then_with(|| a.id.cmp(&b.id))
        }),
        SortField::Artist => torrents.sort_by(|a, b| {
            a.artist_names
                .to_lowercase()
                .cmp(&b.artist_names.to_lowercase())
                .then_with(|| {
                    a.album_name
                        .to_lowercase()
                        .cmp(&b.album_name.to_lowercase())
                })
                .then_with(|| a.year.cmp(&b.year))
                .then_with(|| a.id.cmp(&b.id))
        }),
        SortField::Album => torrents.sort_by(|a, b| {
            a.album_name
                .to_lowercase()
                .cmp(&b.album_name.to_lowercase())
                .then_with(|| {
                    a.artist_names
                        .to_lowercase()
                        .cmp(&b.artist_names.to_lowercase())
                })
                .then_with(|| a.id.cmp(&b.id))
        }),
        SortField::Year => torrents.sort_by(|a, b| {
            b.year
                .cmp(&a.year)
                .then_with(|| {
                    a.artist_names
                        .to_lowercase()
                        .cmp(&b.artist_names.to_lowercase())
                })
                .then_with(|| {
                    a.album_name
                        .to_lowercase()
                        .cmp(&b.album_name.to_lowercase())
                })
                .then_with(|| a.id.cmp(&b.id))
        }),
        SortField::Size => torrents.sort_by(|a, b| {
            b.size_bytes
                .cmp(&a.size_bytes)
                .then_with(|| a.id.cmp(&b.id))
        }),
    }
}

pub fn filter_by_search(torrents: Vec<Torrent>, query: &str) -> Vec<Torrent> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return torrents;
    }
    torrents
        .into_iter()
        .filter(|t| {
            t.artist_names.to_lowercase().contains(&needle)
                || t.album_name.to_lowercase().contains(&needle)
                || t.year.to_string().contains(&needle)
                || t.id.to_string().contains(&needle)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::{
        fs::{self, File},
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };

    use rand::{SeedableRng, rngs::StdRng};

    use super::*;

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir_path(label: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "redman_filter_test_{}_{}_{}",
            std::process::id(),
            label,
            n
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn torrent(id: u32, artist: &str, album: &str, year: u32, size: u64, weight: u32) -> Torrent {
        Torrent {
            id,
            album_name: album.to_string(),
            artist_names: artist.to_string(),
            year,
            release_type: 1,
            media: "CD".to_string(),
            format: "MP3".to_string(),
            encoding: "V0 (VBR)".to_string(),
            file_count: 10,
            size_bytes: size,
            weight,
        }
    }

    #[test]
    fn order_by_weight_shuffled_groups_interleaved_weights_in_descending_order() {
        let input = vec![
            torrent(1, "A", "1", 2020, 100, 5),
            torrent(2, "B", "2", 2020, 100, 20),
            torrent(3, "C", "3", 2020, 100, 5),
            torrent(4, "D", "4", 2020, 100, 10),
            torrent(5, "E", "5", 2020, 100, 20),
            torrent(6, "F", "6", 2020, 100, 5),
            torrent(7, "G", "7", 2020, 100, 20),
        ];

        let mut rng = StdRng::seed_from_u64(42);
        let ordered = order_by_weight_shuffled(input, &mut rng);

        let weights: Vec<u32> = ordered.iter().map(|t| t.weight).collect();
        assert_eq!(weights, vec![20, 20, 20, 10, 5, 5, 5]);

        let high_ids: HashSet<u32> = ordered[0..3].iter().map(|t| t.id).collect();
        assert_eq!(high_ids, HashSet::from([2, 5, 7]));
        let low_ids: HashSet<u32> = ordered[4..7].iter().map(|t| t.id).collect();
        assert_eq!(low_ids, HashSet::from([1, 3, 6]));
    }

    #[test]
    fn load_torrent_dir_ids_ignores_non_torrent_files() {
        let dir = temp_dir_path("dir_ids");
        File::create(dir.join("Artist - Album-12345.torrent")).unwrap();
        File::create(dir.join("UPPER-67890.TORRENT")).unwrap();
        File::create(dir.join("notes-99999.txt")).unwrap();
        File::create(dir.join("backup-11111.torrent.bak")).unwrap();
        File::create(dir.join("nodigits.torrent")).unwrap();
        fs::create_dir(dir.join("subdir-55555.torrent")).unwrap();

        let ids = load_torrent_dir_ids(&dir).unwrap();
        assert_eq!(ids, HashSet::from([12345, 67890]));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sort_and_search_work_as_expected() {
        let mut list = vec![
            torrent(1, "Miles Davis", "Kind of Blue", 1959, 90, 5),
            torrent(2, "Aphex Twin", "Selected Ambient Works", 1992, 150, 15),
            torrent(3, "Boards of Canada", "Geogaddi", 2002, 120, 10),
        ];

        sort_torrents(&mut list, SortField::Artist);
        assert_eq!(list.iter().map(|t| t.id).collect::<Vec<_>>(), vec![2, 3, 1]);

        sort_torrents(&mut list, SortField::Year);
        assert_eq!(list.iter().map(|t| t.id).collect::<Vec<_>>(), vec![3, 2, 1]);

        sort_torrents(&mut list, SortField::Size);
        assert_eq!(list.iter().map(|t| t.id).collect::<Vec<_>>(), vec![2, 3, 1]);

        let found = filter_by_search(list, "ambient");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, 2);
    }
}
