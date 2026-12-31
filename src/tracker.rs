use std::{
    path::{Path, PathBuf},
    sync::LazyLock,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow};
use html_escape::decode_html_entities;
use regex::Regex;
use reqwest::{Client, Response, StatusCode};
use serde::{Deserialize, Deserializer};
use tokio::sync::Mutex;
use url::Url;

use crate::models::FetchType;

const DEFAULT_MIN_INTERVAL: Duration = Duration::from_millis(150);
const MAX_RETRY_ATTEMPTS: usize = 3;
const MAX_RETRY_AFTER_SECS: u64 = 60;

static CONTENT_DISPOSITION_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"filename=(?:"([^"]+)"|([^;\s]+))"#).expect("valid content-disposition regex")
});

#[derive(Deserialize)]
#[serde(untagged)]
enum StringOrU32 {
    U32(u32),
    String(String),
}

fn deserialize_u32_flexible<'de, D>(deserializer: D) -> std::result::Result<u32, D::Error>
where
    D: Deserializer<'de>,
{
    match StringOrU32::deserialize(deserializer)? {
        StringOrU32::U32(v) => Ok(v),
        StringOrU32::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Ok(0);
            }
            trimmed.parse::<u32>().map_err(serde::de::Error::custom)
        }
    }
}

fn deserialize_opt_u32_flexible<'de, D>(
    deserializer: D,
) -> std::result::Result<Option<u32>, D::Error>
where
    D: Deserializer<'de>,
{
    match Option::<StringOrU32>::deserialize(deserializer)? {
        None => Ok(None),
        Some(StringOrU32::U32(v)) => Ok(Some(v)),
        Some(StringOrU32::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            trimmed
                .parse::<u32>()
                .map(Some)
                .map_err(serde::de::Error::custom)
        }
    }
}

#[derive(Debug, Deserialize)]
struct ApiResponseCollage {
    status: String,
    response: CollageData,
}

#[derive(Debug, Deserialize)]
struct ApiResponseArtist {
    status: String,
    response: ArtistData,
}

#[derive(Debug, Deserialize)]
struct ApiResponseTorrent {
    status: Option<String>,
    response: TorrentResponse,
}

#[derive(Debug, Deserialize)]
struct TorrentResponse {
    torrent: TorrentData,
}

#[derive(Debug, Deserialize)]
struct TorrentData {
    #[serde(rename = "isFreeload")]
    is_freeload: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CollageData {
    pub id: u32,
    pub name: String,
    #[serde(rename = "collageCategoryName", default)]
    pub collage_category_name: String,
    #[serde(default, deserialize_with = "deserialize_opt_u32_flexible")]
    pub pages: Option<u32>,
    #[serde(rename = "torrentgroups", default)]
    pub torrent_groups: Vec<TorrentGroupCollage>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ArtistData {
    pub id: u32,
    pub name: String,
    #[serde(alias = "torrentgroup", default)]
    pub torrent_groups: Vec<TorrentGroupArtist>,
}

#[derive(Debug, Clone)]
pub enum GroupData {
    CollageData(CollageData),
    ArtistData(ArtistData),
}

#[derive(Debug, Clone, Deserialize)]
pub struct TorrentGroupCollage {
    pub name: String,
    #[serde(deserialize_with = "deserialize_u32_flexible")]
    pub year: u32,
    #[serde(alias = "releaseType", deserialize_with = "deserialize_u32_flexible")]
    pub release_type: u32,
    #[serde(rename = "musicInfo")]
    pub music_info: MusicInfo,
    #[serde(default)]
    pub torrents: Vec<TorrentApi>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TorrentGroupArtist {
    #[serde(alias = "groupName")]
    pub name: String,
    #[serde(alias = "groupYear", deserialize_with = "deserialize_u32_flexible")]
    pub year: u32,
    #[serde(alias = "releaseType", deserialize_with = "deserialize_u32_flexible")]
    pub release_type: u32,
    #[serde(alias = "torrent", default)]
    pub torrents: Vec<TorrentApi>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MusicInfo {
    #[serde(default)]
    pub artists: Vec<Artist>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Artist {
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TorrentApi {
    #[serde(alias = "torrentid", alias = "id")]
    pub torrent_id: u32,
    pub media: String,
    pub format: String,
    pub encoding: String,
    #[serde(rename = "fileCount")]
    pub file_count: u32,
    pub size: u64,
}

pub fn decode_group_entities(data: &mut GroupData) {
    match data {
        GroupData::ArtistData(artist) => {
            artist.name = decode_html_entities(&artist.name).into_owned();
            for group in &mut artist.torrent_groups {
                group.name = decode_html_entities(&group.name).into_owned();
            }
        }
        GroupData::CollageData(collage) => {
            collage.name = decode_html_entities(&collage.name).into_owned();
            collage.collage_category_name =
                decode_html_entities(&collage.collage_category_name).into_owned();
            for group in &mut collage.torrent_groups {
                group.name = decode_html_entities(&group.name).into_owned();
                for artist in &mut group.music_info.artists {
                    artist.name = decode_html_entities(&artist.name).into_owned();
                }
            }
        }
    }
}

pub fn normalize_base_url(raw: &str) -> Result<Url> {
    let mut url = Url::parse(raw).with_context(|| format!("Invalid base URL: {}", raw))?;
    if !url.path().ends_with('/') {
        let mut path = url.path().to_string();
        path.push('/');
        url.set_path(&path);
    }
    Ok(url)
}

pub fn build_endpoint_url(base_url: &Url, relative: &str) -> Result<Url> {
    base_url
        .join(relative)
        .with_context(|| format!("Failed to construct endpoint URL for {}", relative))
}

pub fn parse_content_disposition_filename(header_value: &str) -> Result<String> {
    let caps = CONTENT_DISPOSITION_RE
        .captures(header_value)
        .ok_or_else(|| {
            anyhow!(
                "Could not parse torrent filename from Content-Disposition: {}",
                header_value
            )
        })?;
    let raw = caps
        .get(1)
        .or_else(|| caps.get(2))
        .map(|m| m.as_str())
        .ok_or_else(|| anyhow!("Missing filename capture in Content-Disposition"))?;

    let basename = raw.rsplit(['/', '\\']).next().unwrap_or("");
    if basename.is_empty() || basename == "." || basename == ".." {
        return Err(anyhow!(
            "Invalid filename in Content-Disposition header: {}",
            header_value
        ));
    }
    let safe_name = Path::new(basename)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty() && *n != "." && *n != "..")
        .ok_or_else(|| {
            anyhow!(
                "Unsafe filename in Content-Disposition header: {}",
                header_value
            )
        })?;

    Ok(safe_name.to_string())
}

pub fn should_fallback_without_token(status: StatusCode, body: &str) -> bool {
    if !status.is_client_error()
        || matches!(
            status,
            StatusCode::UNAUTHORIZED
                | StatusCode::FORBIDDEN
                | StatusCode::NOT_FOUND
                | StatusCode::TOO_MANY_REQUESTS
        )
    {
        return false;
    }

    let lower = body.to_ascii_lowercase();
    let indicates_token_shortage = lower.contains("not enough")
        || lower.contains("do not have")
        || lower.contains("don't have")
        || lower.contains("no tokens")
        || lower.contains("no freeleech tokens")
        || lower.contains("out of")
        || lower.contains("insufficient");
    if indicates_token_shortage {
        return false;
    }

    lower.contains("already freeleech")
        || lower.contains("already freeload")
        || lower.contains("neutral leech")
        || lower.contains("freeleech torrent")
        || lower.contains("freeload torrent")
}

pub struct TrackerClient {
    client: Client,
    base_url: Url,
    api_key: String,
    last_request: Mutex<Option<Instant>>,
    min_interval: Duration,
}

impl TrackerClient {
    pub fn new(base_url: Url, api_key: String) -> Result<Self> {
        let normalized = normalize_base_url(base_url.as_str())?;
        Ok(Self {
            client: Client::new(),
            base_url: normalized,
            api_key,
            last_request: Mutex::new(None),
            min_interval: DEFAULT_MIN_INTERVAL,
        })
    }

    async fn wait_rate_limit(&self) {
        let mut last = self.last_request.lock().await;
        if let Some(prev) = *last {
            let elapsed = prev.elapsed();
            if elapsed < self.min_interval {
                tokio::time::sleep(self.min_interval - elapsed).await;
            }
        }
        *last = Some(Instant::now());
    }

    async fn send_with_retry(&self, url: Url) -> Result<Response> {
        for attempt in 0..MAX_RETRY_ATTEMPTS {
            self.wait_rate_limit().await;
            let response = self
                .client
                .get(url.clone())
                .header("Authorization", &self.api_key)
                .send()
                .await
                .with_context(|| format!("Request failed for {}", url))?;

            if response.status() == StatusCode::TOO_MANY_REQUESTS
                && attempt + 1 < MAX_RETRY_ATTEMPTS
            {
                let delay = parse_retry_after(&response)
                    .unwrap_or_else(|| Duration::from_secs(1u64 << attempt));
                tokio::time::sleep(delay).await;
                continue;
            }

            return Ok(response);
        }

        Err(anyhow!(
            "Tracker rate limit exceeded after {} attempts for {}",
            MAX_RETRY_ATTEMPTS,
            url
        ))
    }

    pub async fn fetch_group(&self, fetch_type: FetchType, id: u32) -> Result<GroupData> {
        let mut data = match fetch_type {
            FetchType::Artist => {
                let url = build_endpoint_url(
                    &self.base_url,
                    &format!("ajax.php?action=artist&id={}&artistreleases=1", id),
                )?;
                let response = self.send_with_retry(url).await?;
                let status = response.status();
                if !status.is_success() {
                    let body = response.text().await.unwrap_or_default();
                    return Err(anyhow!(
                        "Tracker API returned HTTP {} for artist {}: {}",
                        status,
                        id,
                        body
                    ));
                }
                let parsed: ApiResponseArtist = response.json().await?;
                if parsed.status != "success" {
                    return Err(anyhow!("API returned error status: {}", parsed.status));
                }
                GroupData::ArtistData(parsed.response)
            }
            FetchType::Collage => {
                let mut collage = self.fetch_collage_page(id, None).await?;
                let total_pages = collage.pages.unwrap_or(1);
                for page in 2..=total_pages {
                    let next = self.fetch_collage_page(id, Some(page)).await?;
                    collage.torrent_groups.extend(next.torrent_groups);
                }
                GroupData::CollageData(collage)
            }
        };

        decode_group_entities(&mut data);
        Ok(data)
    }

    async fn fetch_collage_page(&self, id: u32, page: Option<u32>) -> Result<CollageData> {
        let relative = match page {
            Some(p) => format!("ajax.php?action=collage&id={}&page={}", id, p),
            None => format!("ajax.php?action=collage&id={}", id),
        };
        let url = build_endpoint_url(&self.base_url, &relative)?;
        let response = self.send_with_retry(url).await?;
        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(anyhow!(
                "Tracker API returned HTTP {} for collage {}: {}",
                status,
                id,
                body
            ));
        }
        let parsed: ApiResponseCollage = response.json().await?;
        if parsed.status != "success" {
            return Err(anyhow!("API returned error status: {}", parsed.status));
        }
        Ok(parsed.response)
    }

    pub async fn is_freeload(&self, torrent_id: u32) -> Result<bool> {
        let url = build_endpoint_url(
            &self.base_url,
            &format!("ajax.php?action=torrent&id={}", torrent_id),
        )?;
        let response = self.send_with_retry(url).await?;
        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(anyhow!(
                "Tracker API returned HTTP {} checking torrent {}: {}",
                status,
                torrent_id,
                body
            ));
        }
        let parsed: ApiResponseTorrent = response.json().await?;
        if let Some(api_status) = parsed.status
            && api_status != "success"
        {
            return Err(anyhow!(
                "Tracker API returned status {} checking torrent {}",
                api_status,
                torrent_id
            ));
        }
        Ok(parsed.response.torrent.is_freeload)
    }

    pub async fn download_torrent_file(
        &self,
        torrent_id: u32,
        torrent_dir: &Path,
        use_fl: bool,
    ) -> Result<PathBuf> {
        let response = self.request_torrent_download(torrent_id, use_fl).await?;
        if response.status().is_success() {
            return write_torrent_response(torrent_dir, response).await;
        }

        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        if use_fl && should_fallback_without_token(status, &body) {
            let retry_response = self.request_torrent_download(torrent_id, false).await?;
            if retry_response.status().is_success() {
                return write_torrent_response(torrent_dir, retry_response).await;
            }
            let retry_status = retry_response.status();
            let retry_body = retry_response.text().await.unwrap_or_default();
            return Err(anyhow!(
                "Error downloading torrent {} without token (HTTP {}): {}",
                torrent_id,
                retry_status,
                retry_body
            ));
        }

        Err(anyhow!(
            "Error downloading torrent {} (HTTP {}): {}",
            torrent_id,
            status,
            body
        ))
    }

    async fn request_torrent_download(&self, torrent_id: u32, use_fl: bool) -> Result<Response> {
        let token_flag = if use_fl { 1 } else { 0 };
        let url = build_endpoint_url(
            &self.base_url,
            &format!(
                "ajax.php?action=download&id={}&usetoken={}",
                torrent_id, token_flag
            ),
        )?;
        self.send_with_retry(url).await
    }
}

fn parse_retry_after(response: &Response) -> Option<Duration> {
    let value = response.headers().get("retry-after")?.to_str().ok()?;
    let secs = value.trim().parse::<u64>().ok()?;
    Some(Duration::from_secs(secs.min(MAX_RETRY_AFTER_SECS)))
}

async fn write_torrent_response(torrent_dir: &Path, response: Response) -> Result<PathBuf> {
    let header_value = response
        .headers()
        .get("content-disposition")
        .ok_or_else(|| anyhow!("Response headers do not contain Content-Disposition"))?
        .to_str()
        .map_err(|e| anyhow!("Invalid Content-Disposition header value: {}", e))?;

    let filename = parse_content_disposition_filename(header_value)?;
    let path = torrent_dir.join(filename);
    let bytes = response.bytes().await?;
    tokio::fs::write(&path, &bytes)
        .await
        .with_context(|| format!("Failed to write torrent file to {}", path.display()))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_joining_works_with_or_without_trailing_slash() {
        let with_slash = normalize_base_url("https://redacted.sh/").unwrap();
        let without_slash = normalize_base_url("https://redacted.sh").unwrap();
        let subpath = normalize_base_url("https://example.org/tracker").unwrap();

        assert_eq!(
            build_endpoint_url(&with_slash, "ajax.php?action=collage&id=42")
                .unwrap()
                .as_str(),
            "https://redacted.sh/ajax.php?action=collage&id=42"
        );
        assert_eq!(
            build_endpoint_url(&without_slash, "ajax.php?action=collage&id=42")
                .unwrap()
                .as_str(),
            "https://redacted.sh/ajax.php?action=collage&id=42"
        );
        assert_eq!(
            build_endpoint_url(&subpath, "ajax.php?action=artist&id=7")
                .unwrap()
                .as_str(),
            "https://example.org/tracker/ajax.php?action=artist&id=7"
        );
    }

    #[test]
    fn content_disposition_strips_path_traversal_components() {
        assert_eq!(
            parse_content_disposition_filename(
                r#"attachment; filename="Artist - Album-123.torrent""#
            )
            .unwrap(),
            "Artist - Album-123.torrent"
        );
        assert_eq!(
            parse_content_disposition_filename(
                r#"attachment; filename="../../etc/evil-456.torrent""#
            )
            .unwrap(),
            "evil-456.torrent"
        );
        assert_eq!(
            parse_content_disposition_filename(
                r#"attachment; filename="..\\..\\evil-789.torrent""#
            )
            .unwrap(),
            "evil-789.torrent"
        );
        assert!(parse_content_disposition_filename(r#"attachment; filename="..""#).is_err());
        assert!(parse_content_disposition_filename("attachment").is_err());
    }

    #[test]
    fn fallback_without_token_only_triggers_for_already_freeleech_errors() {
        assert!(should_fallback_without_token(
            StatusCode::BAD_REQUEST,
            r#"{"status":"failure","error":"Torrent is already freeleech"}"#
        ));
        assert!(should_fallback_without_token(
            StatusCode::BAD_REQUEST,
            r#"{"status":"failure","error":"Cannot use tokens on neutral leech torrents"}"#
        ));
        assert!(should_fallback_without_token(
            StatusCode::BAD_REQUEST,
            r#"{"status":"failure","error":"Torrent is already freeload"}"#
        ));

        assert!(!should_fallback_without_token(
            StatusCode::BAD_REQUEST,
            r#"{"status":"failure","error":"You do not have any freeleech tokens left"}"#
        ));
        assert!(!should_fallback_without_token(
            StatusCode::BAD_REQUEST,
            r#"{"status":"failure","error":"Not enough freeleech tokens"}"#
        ));
        assert!(!should_fallback_without_token(
            StatusCode::BAD_REQUEST,
            r#"{"status":"failure","error":"You cannot use a freeleech token on torrents over 2 GB"}"#
        ));
        assert!(!should_fallback_without_token(
            StatusCode::BAD_REQUEST,
            r#"{"status":"failure","error":"You cannot use freeleech tokens while on ratio watch"}"#
        ));
        assert!(!should_fallback_without_token(
            StatusCode::TOO_MANY_REQUESTS,
            "rate limit exceeded"
        ));
        assert!(!should_fallback_without_token(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Torrent is already freeleech"
        ));
        assert!(!should_fallback_without_token(
            StatusCode::UNAUTHORIZED,
            "Torrent is already freeleech"
        ));
    }

    #[test]
    fn collage_payload_parses_string_or_int_fields_and_pages() {
        let json = r#"{
            "status": "success",
            "response": {
                "id": 99,
                "name": "Rock &amp; Roll",
                "collageCategoryName": "Genre",
                "pages": 3,
                "torrentgroups": [
                    {
                        "name": "Album &quot;One&quot;",
                        "year": "1995",
                        "releaseType": "1",
                        "musicInfo": { "artists": [{ "name": "Simon &amp; Garfunkel" }] },
                        "torrents": [
                            {
                                "torrentid": 500,
                                "media": "CD",
                                "format": "MP3",
                                "encoding": "V0 (VBR)",
                                "fileCount": 12,
                                "size": 75000000
                            }
                        ]
                    }
                ]
            }
        }"#;

        let parsed: ApiResponseCollage = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.response.pages, Some(3));
        assert_eq!(parsed.response.torrent_groups[0].year, 1995);
        assert_eq!(parsed.response.torrent_groups[0].release_type, 1);

        let mut data = GroupData::CollageData(parsed.response);
        decode_group_entities(&mut data);
        let GroupData::CollageData(c) = data else {
            panic!("expected collage");
        };
        assert_eq!(c.name, "Rock & Roll");
        assert_eq!(c.torrent_groups[0].name, "Album \"One\"");
        assert_eq!(
            c.torrent_groups[0].music_info.artists[0].name,
            "Simon & Garfunkel"
        );
    }

    #[test]
    fn artist_and_blank_pages_deserialize_and_decode_once() {
        let collage_json = r#"{
            "status": "success",
            "response": {
                "id": 100,
                "name": "Literal &amp;amp; Entity",
                "pages": "",
                "torrentgroups": []
            }
        }"#;
        let parsed_collage: ApiResponseCollage = serde_json::from_str(collage_json).unwrap();
        assert_eq!(parsed_collage.response.pages, None);
        let mut collage_data = GroupData::CollageData(parsed_collage.response);
        decode_group_entities(&mut collage_data);
        let GroupData::CollageData(c) = collage_data else {
            panic!("expected collage");
        };
        assert_eq!(c.name, "Literal &amp; Entity");

        let artist_json = r#"{
            "status": "success",
            "response": {
                "id": 7,
                "name": "Belle &amp; Sebastian",
                "torrentgroup": [
                    {
                        "groupName": "If You&#039;re Feeling Sinister",
                        "groupYear": 1996,
                        "releaseType": 1,
                        "torrent": []
                    }
                ]
            }
        }"#;
        let parsed_artist: ApiResponseArtist = serde_json::from_str(artist_json).unwrap();
        let mut artist_data = GroupData::ArtistData(parsed_artist.response);
        decode_group_entities(&mut artist_data);
        let GroupData::ArtistData(a) = artist_data else {
            panic!("expected artist");
        };
        assert_eq!(a.name, "Belle & Sebastian");
        assert_eq!(a.torrent_groups[0].name, "If You're Feeling Sinister");
    }
}
