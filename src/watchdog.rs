use crate::alerts::{AlertEvent, AlertManager};
use crate::model::TargetSelector;
use crate::process::ProcessManager;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tokio::sync::RwLock;
use tracing::warn;

pub struct Watchdog {
    manager: Arc<RwLock<ProcessManager>>,
    system: System,
    interval: Duration,
    alert_manager: Option<AlertManager>,
    raw_pids: Vec<u32>,
    pids_buf: Vec<Pid>,
    metrics_buf: HashMap<u32, (f32, u64)>,
}

impl Watchdog {
    pub fn new(
        manager: Arc<RwLock<ProcessManager>>,
        interval_secs: u64,
        alert_manager: Option<AlertManager>,
    ) -> Self {
        Self {
            manager,
            system: System::new(),
            interval: Duration::from_secs(interval_secs),
            alert_manager,
            raw_pids: Vec::new(),
            pids_buf: Vec::new(),
            metrics_buf: HashMap::new(),
        }
    }

    pub async fn run_loop(mut self) {
        let mut ticker = tokio::time::interval(self.interval);
        loop {
            ticker.tick().await;

            // 1. Collect active managed worker PIDs only; skip sysinfo scan when idle.
            {
                let mgr = self.manager.read().await;
                mgr.fill_active_pids(&mut self.raw_pids);
            }
            if self.raw_pids.is_empty() {
                continue;
            }

            self.pids_buf.clear();
            self.pids_buf
                .extend(self.raw_pids.iter().copied().map(Pid::from_u32));

            // 2. Refresh CPU and RSS only for managed PIDs.
            let refresh_kind = ProcessRefreshKind::nothing().with_cpu().with_memory();
            self.system.refresh_processes_specifics(
                ProcessesToUpdate::Some(&self.pids_buf),
                true,
                refresh_kind,
            );

            self.metrics_buf.clear();
            for &pid in &self.pids_buf {
                if let Some(process) = self.system.process(pid) {
                    self.metrics_buf
                        .insert(pid.as_u32(), (process.cpu_usage(), process.memory()));
                }
            }

            // 3. Update metrics and check for crashes
            let exceeding_workers = {
                let mut mgr = self.manager.write().await;
                mgr.update_metrics(&self.metrics_buf);
                mgr.check_health_and_restart().await;
                mgr.get_workers_exceeding_memory()
            };

            // 4. Handle max memory reloads
            for worker_id in exceeding_workers {
                warn!(
                    "[WATCHDOG] Worker #{} exceeded max_memory_restart! Initiating graceful restart...",
                    worker_id
                );
                if let Some(ref alerts) = self.alert_manager {
                    alerts.send(AlertEvent::MemoryLimitExceeded {
                        app: format!("worker-{}", worker_id),
                        worker_id,
                        memory_bytes: 0,
                        limit_bytes: 0,
                    });
                }
                let mut mgr = self.manager.write().await;
                let _ = mgr
                    .restart(&TargetSelector::Id(worker_id), Duration::from_millis(5000))
                    .await;
            }
        }
    }
}
