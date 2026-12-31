use crate::model::{LogEntry, LogStreamType};
use std::collections::VecDeque;
use std::sync::{Arc, RwLock};
use tokio::sync::broadcast;

pub struct LogFilter<'a> {
    pub app_name: Option<&'a str>,
    pub worker_id: Option<u32>,
    pub stream: LogStreamType,
    cron_prefixed: Option<String>,
}

impl<'a> LogFilter<'a> {
    pub fn new(app_name: Option<&'a str>, worker_id: Option<u32>, stream: LogStreamType) -> Self {
        let cron_prefixed = if worker_id.is_none() {
            app_name
                .filter(|a| *a != "cron" && !a.starts_with("cron:"))
                .map(|a| format!("cron:{}", a))
        } else {
            None
        };
        Self {
            app_name,
            worker_id,
            stream,
            cron_prefixed,
        }
    }

    pub fn matches(&self, entry: &LogEntry) -> bool {
        let stream_ok = match self.stream {
            LogStreamType::All => true,
            LogStreamType::Stdout => entry.stream == "out",
            LogStreamType::Stderr => entry.stream == "err",
        };
        if !stream_ok {
            return false;
        }
        // When targeting a specific worker ID, require exact app_name match so
        // cron logs (which also use worker_id 0) never leak into worker #0 logs.
        if let Some(wid) = self.worker_id {
            return entry.worker_id == wid
                && self.app_name.is_none_or(|app| entry.app_name == app);
        }
        match self.app_name {
            None => true,
            Some("cron") => entry.app_name.starts_with("cron:"),
            Some(app) if app.starts_with("cron:") => entry.app_name == app,
            Some(app) => {
                entry.app_name == app
                    || self.cron_prefixed.as_deref() == Some(entry.app_name.as_str())
            }
        }
    }
}

#[derive(Clone)]
pub struct LogHub {
    buffer: Arc<RwLock<VecDeque<LogEntry>>>,
    max_size: usize,
    tx: broadcast::Sender<LogEntry>,
}

impl LogHub {
    pub fn new(max_size: usize) -> Self {
        let (tx, _rx) = broadcast::channel(1000);
        Self {
            buffer: Arc::new(RwLock::new(VecDeque::with_capacity(max_size))),
            max_size,
            tx,
        }
    }

    pub fn push(&self, entry: LogEntry) {
        let for_tx = if self.tx.receiver_count() > 0 {
            Some(entry.clone())
        } else {
            None
        };
        {
            let mut buf = self.buffer.write().unwrap();
            if buf.len() >= self.max_size {
                buf.pop_front();
            }
            buf.push_back(entry);
        }
        // Broadcast only when active subscribers exist.
        if let Some(tx_entry) = for_tx {
            let _ = self.tx.send(tx_entry);
        }
    }

    pub fn get_recent(&self, app_name: Option<&str>, limit: usize) -> Vec<LogEntry> {
        let filter = LogFilter::new(app_name, None, LogStreamType::All);
        self.get_recent_filtered(&filter, limit)
    }

    pub fn get_recent_filtered(&self, filter: &LogFilter<'_>, limit: usize) -> Vec<LogEntry> {
        let buf = self.buffer.read().unwrap();
        let mut results: Vec<LogEntry> = buf
            .iter()
            .rev()
            .filter(|e| filter.matches(e))
            .take(limit)
            .cloned()
            .collect();
        results.reverse();
        results
    }

    pub fn subscribe(&self) -> broadcast::Receiver<LogEntry> {
        self.tx.subscribe()
    }

    pub fn clear(&self) {
        let mut buf = self.buffer.write().unwrap();
        buf.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::Timestamp;

    #[test]
    fn test_ring_buffer_cron_filtering() {
        let hub = LogHub::new(50);
        hub.push(LogEntry {
            timestamp: Timestamp::now(),
            app_name: "web-api".to_string(),
            worker_id: 0,
            stream: "out".to_string(),
            message: "Listening on :3000".to_string(),
        });
        hub.push(LogEntry {
            timestamp: Timestamp::now(),
            app_name: "cron:backup".to_string(),
            worker_id: 0,
            stream: "out".to_string(),
            message: "Backup DB created".to_string(),
        });
        hub.push(LogEntry {
            timestamp: Timestamp::now(),
            app_name: "cron:cleanup".to_string(),
            worker_id: 0,
            stream: "err".to_string(),
            message: "Cleanup failed: disk full".to_string(),
        });

        // 1. All cron logs via "cron"
        let cron_logs = hub.get_recent(Some("cron"), 10);
        assert_eq!(cron_logs.len(), 2);

        // 2. Exact cron job via "cron:backup"
        let backup_logs = hub.get_recent(Some("cron:backup"), 10);
        assert_eq!(backup_logs.len(), 1);
        assert_eq!(backup_logs[0].message, "Backup DB created");

        // 3. Exact cron job via bare name "backup"
        let bare_backup = hub.get_recent(Some("backup"), 10);
        assert_eq!(bare_backup.len(), 1);
        assert_eq!(bare_backup[0].message, "Backup DB created");

        // 4. Non-cron app
        let web_logs = hub.get_recent(Some("web-api"), 10);
        assert_eq!(web_logs.len(), 1);

        // 5. All logs
        let all_logs = hub.get_recent(None, 10);
        assert_eq!(all_logs.len(), 3);

        // 6. Limit keeps most recent entries in chronological order
        let latest_two = hub.get_recent(None, 2);
        assert_eq!(latest_two.len(), 2);
        assert_eq!(latest_two[0].message, "Backup DB created");
        assert_eq!(latest_two[1].message, "Cleanup failed: disk full");
    }

    #[test]
    fn test_ring_buffer_worker_id_excludes_other_apps_and_cron() {
        let hub = LogHub::new(50);
        for (app_name, worker_id, message) in [
            ("web-api", 0, "web worker 0"),
            ("web-api", 1, "web worker 1"),
            ("other-app", 0, "other worker 0"),
            ("cron:web-api", 0, "cron sharing name and id 0"),
        ] {
            hub.push(LogEntry {
                timestamp: Timestamp::now(),
                app_name: app_name.to_string(),
                worker_id,
                stream: "out".to_string(),
                message: message.to_string(),
            });
        }

        let filter = LogFilter::new(Some("web-api"), Some(0), LogStreamType::All);
        let logs = hub.get_recent_filtered(&filter, 10);
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].message, "web worker 0");
    }

    #[test]
    fn test_ring_buffer_stream_filter_before_limit() {
        let hub = LogHub::new(50);
        hub.push(LogEntry {
            timestamp: Timestamp::now(),
            app_name: "web-api".to_string(),
            worker_id: 0,
            stream: "err".to_string(),
            message: "old error".to_string(),
        });
        for i in 0..5 {
            hub.push(LogEntry {
                timestamp: Timestamp::now(),
                app_name: "web-api".to_string(),
                worker_id: 0,
                stream: "out".to_string(),
                message: format!("stdout {}", i),
            });
        }

        let filter = LogFilter::new(Some("web-api"), Some(0), LogStreamType::Stderr);
        let logs = hub.get_recent_filtered(&filter, 2);
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].message, "old error");
    }
}
