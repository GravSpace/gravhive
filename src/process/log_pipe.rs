use crate::model::LogEntry;
use crate::ring_buffer::LogHub;
use jiff::Timestamp;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};

pub(super) struct LogPipeConfig {
    pub app_name: String,
    pub worker_id: u32,
    pub stream: &'static str,
    pub file_path: PathBuf,
    pub max_rotate_size: Option<u64>,
    pub rotate_keep: u32,
    pub compress: bool,
    pub log_hub: LogHub,
}

/// Spawns an async task that reads lines from a child stdio pipe, pushes them
/// to `LogHub`, and appends them via a persistent file handle with in-memory
/// rotation size tracking.
pub(super) fn spawn_log_pipe<R>(pipe: R, cfg: LogPipeConfig)
where
    R: AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut reader = BufReader::new(pipe).lines();
        let (mut file, mut bytes_written) = open_log_file_checked(&cfg.file_path);
        let mut fmt_buf = String::with_capacity(256);

        while let Ok(Some(line)) = reader.next_line().await {
            let now = Timestamp::now();

            if let Some(max_bytes) = cfg.max_rotate_size {
                if bytes_written >= max_bytes {
                    rotate_and_reopen(&cfg, &mut file, &mut bytes_written);
                }
            }

            if file.is_none() {
                let (opened, len) = open_log_file_checked(&cfg.file_path);
                file = opened;
                bytes_written = len;
            }

            if let Some(ref mut f) = file {
                bytes_written =
                    bytes_written.saturating_add(write_log_line(f, &mut fmt_buf, now, &line));
            }

            cfg.log_hub.push(LogEntry {
                timestamp: now,
                app_name: cfg.app_name.clone(),
                worker_id: cfg.worker_id,
                stream: cfg.stream.to_string(),
                message: line,
            });
        }
    });
}

fn open_log_file_checked(path: &Path) -> (Option<File>, u64) {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return (None, 0);
        }
    }
    match OpenOptions::new().create(true).append(true).open(path) {
        Ok(file) => {
            let len = file.metadata().map(|m| m.len()).unwrap_or(0);
            (Some(file), len)
        }
        Err(_) => (None, 0),
    }
}

fn write_log_line(file: &mut File, buf: &mut String, ts: Timestamp, line: &str) -> u64 {
    use std::fmt::Write as _;
    buf.clear();
    let _ = writeln!(buf, "[{}] {}", ts, line);
    if file.write_all(buf.as_bytes()).is_ok() {
        buf.len() as u64
    } else {
        0
    }
}

fn rotate_and_reopen(cfg: &LogPipeConfig, file: &mut Option<File>, bytes_written: &mut u64) {
    // Drop handle before rename so the rotated file is cleanly closed.
    *file = None;
    let _ = crate::log_rotate::rotate_file_now(&cfg.file_path, cfg.rotate_keep, cfg.compress);
    let (reopened, len) = open_log_file_checked(&cfg.file_path);
    *file = reopened;
    *bytes_written = len;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_and_write_tracks_bytes_and_rotates() {
        let dir = std::env::temp_dir().join(format!(
            "ghive_log_pipe_test_{}",
            Timestamp::now().as_nanosecond()
        ));
        let _ = fs::create_dir_all(&dir);
        let log_path = dir.join("app-0-out.log");

        let (mut f, len) = open_log_file_checked(&log_path);
        assert_eq!(len, 0);
        let mut buf = String::new();
        let written = write_log_line(f.as_mut().unwrap(), &mut buf, Timestamp::now(), "hello");
        assert!(written > 5);

        let cfg = LogPipeConfig {
            app_name: "app".to_string(),
            worker_id: 0,
            stream: "out",
            file_path: log_path.clone(),
            max_rotate_size: Some(1),
            rotate_keep: 2,
            compress: false,
            log_hub: LogHub::new(16),
        };
        let mut cur_bytes = written;
        rotate_and_reopen(&cfg, &mut f, &mut cur_bytes);
        assert_eq!(cur_bytes, 0);
        assert!(dir.join("app-0-out.log.1").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn open_log_file_rejects_symlink() {
        let dir = std::env::temp_dir().join(format!(
            "ghive_log_pipe_symlink_{}",
            Timestamp::now().as_nanosecond()
        ));
        let _ = fs::create_dir_all(&dir);
        let target = dir.join("target.log");
        fs::write(&target, "secret").unwrap();
        let link = dir.join("link.log");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let (f, len) = open_log_file_checked(&link);
        assert!(f.is_none());
        assert_eq!(len, 0);
        let _ = fs::remove_dir_all(&dir);
    }
}
