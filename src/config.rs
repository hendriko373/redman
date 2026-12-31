use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, anyhow};
use serde::Deserialize;
use url::Url;

use crate::{tracker::normalize_base_url, transmission::TransmissionConfig};

pub const DEFAULT_BASE_URL: &str = "https://redacted.sh/";
pub const DEFAULT_TRANSMISSION_REMOTE: &str = "transmission-remote";
pub const DEFAULT_TRANSMISSION_HOST: &str = "localhost:9091";
pub const DEFAULT_TRANSMISSION_AUTH: &str = "transmission:transmission";
pub const DEFAULT_WEIGHT: u32 = 10;
pub const DEFAULT_NUMBER: usize = 10;

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct FileConfig {
    pub base_url: Option<String>,
    pub api_key: Option<String>,
    pub pool: Option<PathBuf>,
    pub plex: Option<PathBuf>,
    pub torrent_dir: Option<PathBuf>,
    pub download_dir: Option<PathBuf>,
    pub transmission_remote: Option<String>,
    pub transmission_host: Option<String>,
    pub transmission_auth: Option<String>,
    pub weight: Option<u32>,
    pub number: Option<usize>,
    pub no_fl: Option<bool>,
    pub freeload_only: Option<bool>,
}

#[derive(Debug, Default, Clone)]
pub struct CliOverrides {
    pub config_path: Option<PathBuf>,
    pub base_url: Option<String>,
    pub pool: Option<PathBuf>,
    pub plex: Option<PathBuf>,
    pub torrent_dir: Option<PathBuf>,
    pub download_dir: Option<PathBuf>,
    pub transmission_remote: Option<String>,
    pub transmission_host: Option<String>,
    pub transmission_auth: Option<String>,
    pub weight: Option<u32>,
    pub number: Option<usize>,
    pub no_fl: Option<bool>,
    pub freeload_only: Option<bool>,
}

#[derive(Debug, Default, Clone)]
pub struct EnvConfig {
    pub api_key: Option<String>,
    pub config_path: Option<PathBuf>,
    pub xdg_config_home: Option<PathBuf>,
    pub home: Option<PathBuf>,
}

impl EnvConfig {
    pub fn from_env() -> Self {
        Self {
            api_key: read_non_empty_env("API_KEY"),
            config_path: read_non_empty_env("REDMAN_CONFIG").map(PathBuf::from),
            xdg_config_home: read_non_empty_env("XDG_CONFIG_HOME").map(PathBuf::from),
            home: read_non_empty_env("HOME").map(PathBuf::from),
        }
    }
}

fn read_non_empty_env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

pub fn default_config_path() -> Option<PathBuf> {
    let env = EnvConfig::from_env();
    default_config_path_with(env.xdg_config_home.as_deref(), env.home.as_deref())
}

pub fn default_config_path_with(
    xdg_config_home: Option<&Path>,
    home: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(xdg) = xdg_config_home
        && !xdg.as_os_str().is_empty()
    {
        return Some(xdg.join("redman").join("config.toml"));
    }
    home.filter(|h| !h.as_os_str().is_empty())
        .map(|h| h.join(".config").join("redman").join("config.toml"))
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub base_url: String,
    pub api_key: Option<String>,
    pub pool: Option<PathBuf>,
    pub plex: Option<PathBuf>,
    pub torrent_dir: Option<PathBuf>,
    pub download_dir: Option<PathBuf>,
    pub transmission_remote: String,
    pub transmission_host: String,
    pub transmission_auth: String,
    pub weight: u32,
    pub number: usize,
    pub no_fl: bool,
    pub freeload_only: bool,
}

impl AppConfig {
    pub fn load(cli: &CliOverrides) -> Result<Self> {
        Self::load_with_env(cli, &EnvConfig::from_env())
    }

    pub fn load_with_env(cli: &CliOverrides, env: &EnvConfig) -> Result<Self> {
        let explicit_path = cli.config_path.as_deref().or(env.config_path.as_deref());
        let file_cfg = match explicit_path {
            Some(path) => load_file_config(path)?,
            None => {
                match default_config_path_with(env.xdg_config_home.as_deref(), env.home.as_deref())
                {
                    Some(path) if path.exists() => load_file_config(&path)?,
                    _ => FileConfig::default(),
                }
            }
        };

        Ok(Self {
            base_url: cli
                .base_url
                .clone()
                .or(file_cfg.base_url)
                .unwrap_or_else(|| DEFAULT_BASE_URL.to_string()),
            api_key: env.api_key.clone().or(file_cfg.api_key),
            pool: cli.pool.clone().or(file_cfg.pool),
            plex: cli.plex.clone().or(file_cfg.plex),
            torrent_dir: cli.torrent_dir.clone().or(file_cfg.torrent_dir),
            download_dir: cli.download_dir.clone().or(file_cfg.download_dir),
            transmission_remote: cli
                .transmission_remote
                .clone()
                .or(file_cfg.transmission_remote)
                .unwrap_or_else(|| DEFAULT_TRANSMISSION_REMOTE.to_string()),
            transmission_host: cli
                .transmission_host
                .clone()
                .or(file_cfg.transmission_host)
                .unwrap_or_else(|| DEFAULT_TRANSMISSION_HOST.to_string()),
            transmission_auth: cli
                .transmission_auth
                .clone()
                .or(file_cfg.transmission_auth)
                .unwrap_or_else(|| DEFAULT_TRANSMISSION_AUTH.to_string()),
            weight: cli.weight.or(file_cfg.weight).unwrap_or(DEFAULT_WEIGHT),
            number: cli.number.or(file_cfg.number).unwrap_or(DEFAULT_NUMBER),
            no_fl: cli.no_fl.or(file_cfg.no_fl).unwrap_or(false),
            freeload_only: cli
                .freeload_only
                .or(file_cfg.freeload_only)
                .unwrap_or(false),
        })
    }

    pub fn require_pool(&self) -> Result<&Path> {
        self.pool
            .as_deref()
            .ok_or_else(|| anyhow!("Missing pool database path (set --pool or `pool` in config)"))
    }

    pub fn require_api_key(&self) -> Result<&str> {
        self.api_key
            .as_deref()
            .filter(|k| !k.trim().is_empty())
            .ok_or_else(|| {
                anyhow!("Missing tracker API key (set API_KEY env var or `api_key` in config)")
            })
    }

    pub fn require_download_paths(&self) -> Result<(&Path, &Path, &Path, &Path)> {
        let pool = self.require_pool()?;
        let plex = self.plex.as_deref().ok_or_else(|| {
            anyhow!("Missing Plex database path (set --plex or `plex` in config)")
        })?;
        let torrent_dir = self.torrent_dir.as_deref().ok_or_else(|| {
            anyhow!("Missing torrent directory (set --torrent-dir or `torrent_dir` in config)")
        })?;
        let download_dir = self.download_dir.as_deref().ok_or_else(|| {
            anyhow!("Missing download directory (set --download-dir or `download_dir` in config)")
        })?;
        Ok((pool, plex, torrent_dir, download_dir))
    }

    pub fn require_transfer_dirs(&self) -> Result<(&Path, &Path, &Path)> {
        let pool = self.require_pool()?;
        let torrent_dir = self.torrent_dir.as_deref().ok_or_else(|| {
            anyhow!("Missing torrent directory (set --torrent-dir or `torrent_dir` in config)")
        })?;
        let download_dir = self.download_dir.as_deref().ok_or_else(|| {
            anyhow!("Missing download directory (set --download-dir or `download_dir` in config)")
        })?;
        Ok((pool, torrent_dir, download_dir))
    }

    pub fn base_url_parsed(&self) -> Result<Url> {
        normalize_base_url(&self.base_url)
    }

    pub fn transmission_config(&self, download_dir: PathBuf) -> TransmissionConfig {
        TransmissionConfig {
            remote_exe: self.transmission_remote.clone(),
            host: self.transmission_host.clone(),
            auth: self.transmission_auth.clone(),
            download_dir,
        }
    }
}

fn load_file_config(path: &Path) -> Result<FileConfig> {
    let raw = fs::read_to_string(path)
        .with_context(|| format!("Failed to read config file at {}", path.display()))?;
    toml::from_str(&raw)
        .with_context(|| format!("Failed to parse TOML config at {}", path.display()))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "redman_config_test_{}_{}_{}",
            std::process::id(),
            label,
            n
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn defaults_apply_when_default_config_is_missing() {
        let dir = temp_dir("missing_default");
        let env = EnvConfig {
            xdg_config_home: Some(dir.clone()),
            ..Default::default()
        };

        let cfg = AppConfig::load_with_env(&CliOverrides::default(), &env).unwrap();
        assert_eq!(cfg.base_url, DEFAULT_BASE_URL);
        assert_eq!(cfg.transmission_host, DEFAULT_TRANSMISSION_HOST);
        assert_eq!(cfg.weight, DEFAULT_WEIGHT);
        assert_eq!(cfg.number, DEFAULT_NUMBER);
        assert!(!cfg.no_fl);
        assert!(!cfg.freeload_only);
        assert!(cfg.pool.is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_explicit_config_returns_error() {
        let dir = temp_dir("missing_explicit");
        let missing = dir.join("does-not-exist.toml");
        let cli = CliOverrides {
            config_path: Some(missing),
            ..Default::default()
        };

        assert!(AppConfig::load_with_env(&cli, &EnvConfig::default()).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn precedence_applies_cli_over_env_over_file_over_defaults() {
        let dir = temp_dir("precedence");
        let redman_dir = dir.join("redman");
        fs::create_dir_all(&redman_dir).unwrap();
        let cfg_path = redman_dir.join("config.toml");
        fs::write(
            &cfg_path,
            r#"
base_url = "https://file.example/"
api_key = "file-key"
pool = "/file/pool.db"
plex = "/file/plex.db"
torrent_dir = "/file/torrents"
download_dir = "/file/downloads"
transmission_host = "nas:9091"
transmission_auth = "alice:secret"
weight = 25
number = 15
no_fl = true
freeload_only = false
"#,
        )
        .unwrap();

        let env = EnvConfig {
            api_key: Some("env-key".to_string()),
            xdg_config_home: Some(dir.clone()),
            ..Default::default()
        };
        let cli = CliOverrides {
            pool: Some(PathBuf::from("/cli/pool.db")),
            number: Some(5),
            freeload_only: Some(true),
            ..Default::default()
        };

        let cfg = AppConfig::load_with_env(&cli, &env).unwrap();
        assert_eq!(cfg.base_url, "https://file.example/");
        assert_eq!(cfg.api_key.as_deref(), Some("env-key"));
        assert_eq!(cfg.pool.as_deref(), Some(Path::new("/cli/pool.db")));
        assert_eq!(cfg.plex.as_deref(), Some(Path::new("/file/plex.db")));
        assert_eq!(cfg.transmission_host, "nas:9091");
        assert_eq!(cfg.transmission_auth, "alice:secret");
        assert_eq!(cfg.transmission_remote, DEFAULT_TRANSMISSION_REMOTE);
        assert_eq!(cfg.weight, 25);
        assert_eq!(cfg.number, 5);
        assert!(cfg.no_fl);
        assert!(cfg.freeload_only);

        let _ = fs::remove_dir_all(&dir);
    }
}
