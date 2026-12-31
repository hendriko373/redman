use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow};
use tokio::{fs, process::Command};

#[derive(Debug, Clone)]
pub struct TransmissionConfig {
    pub remote_exe: String,
    pub host: String,
    pub auth: String,
    pub download_dir: PathBuf,
}

#[derive(Debug, Clone)]
pub struct TransmissionClient {
    config: TransmissionConfig,
}

impl TransmissionClient {
    pub fn new(config: TransmissionConfig) -> Self {
        Self { config }
    }

    pub async fn add_torrent(&self, torrent_path: &Path) -> Result<()> {
        let mut cmd = Command::new(&self.config.remote_exe);
        cmd.arg(&self.config.host);
        if !self.config.auth.is_empty() {
            cmd.arg("-n").arg(&self.config.auth);
        }
        cmd.arg("-a")
            .arg(torrent_path)
            .arg("--download-dir")
            .arg(&self.config.download_dir)
            .arg("-s");

        let output = match cmd.output().await {
            Ok(output) => output,
            Err(err) => {
                let _ = fs::remove_file(torrent_path).await;
                return Err(anyhow!(
                    "Failed to execute {} for {}: {}",
                    self.config.remote_exe,
                    torrent_path.display(),
                    err
                ));
            }
        };

        if !output.status.success() {
            let _ = fs::remove_file(torrent_path).await;
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
            let detail = match (stderr.is_empty(), stdout.is_empty()) {
                (false, false) => format!("stderr: {}; stdout: {}", stderr, stdout),
                (false, true) => stderr,
                (true, false) => stdout,
                (true, true) => "no output".to_string(),
            };
            return Err(anyhow!(
                "{} failed with status {} for {}: {}",
                self.config.remote_exe,
                output.status,
                torrent_path.display(),
                detail
            ));
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs::File,
        sync::atomic::{AtomicU64, Ordering},
    };

    use super::*;

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_torrent_path(label: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "redman_transmission_test_{}_{}_{}.torrent",
            std::process::id(),
            label,
            n
        ));
        File::create(&path).unwrap();
        path
    }

    #[tokio::test]
    async fn non_zero_exit_returns_error_and_deletes_torrent_file() {
        let torrent_path = temp_torrent_path("fail");
        assert!(torrent_path.exists());

        let client = TransmissionClient::new(TransmissionConfig {
            remote_exe: "/bin/false".to_string(),
            host: "localhost:9091".to_string(),
            auth: "user:pass".to_string(),
            download_dir: std::env::temp_dir(),
        });

        let err = client.add_torrent(&torrent_path).await.unwrap_err();
        assert!(err.to_string().contains("/bin/false"));
        assert!(!torrent_path.exists());
    }

    #[tokio::test]
    async fn zero_exit_keeps_torrent_file() {
        let torrent_path = temp_torrent_path("ok");
        assert!(torrent_path.exists());

        let client = TransmissionClient::new(TransmissionConfig {
            remote_exe: "/bin/true".to_string(),
            host: "localhost:9091".to_string(),
            auth: String::new(),
            download_dir: std::env::temp_dir(),
        });

        client.add_torrent(&torrent_path).await.unwrap();
        assert!(torrent_path.exists());
        let _ = std::fs::remove_file(&torrent_path);
    }
}
