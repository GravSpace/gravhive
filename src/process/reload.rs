use super::manager::{effective_base_port, matches_target, ProcessManager};
use crate::alerts::AlertEvent;
use crate::events::EventType;
use crate::model::{ProcessConfig, ProcessStatus, TargetSelector};
use crate::process::worker::Worker;
use anyhow::{bail, Result};
use std::collections::HashSet;
use std::net::TcpListener;
use std::time::{Duration, Instant};
use tracing::{error, info, warn};

const PORT_SCAN_WINDOW: u16 = 64;
const TCP_PROBE_TIMEOUT: Duration = Duration::from_millis(250);
const TCP_PROBE_INTERVAL: Duration = Duration::from_millis(100);

struct ReloadCandidate {
    old_id: u32,
    app_name: String,
    instance_idx: usize,
    old_port: Option<u16>,
    config: ProcessConfig,
}

impl ProcessManager {
    /// Performs a zero-downtime rolling reload.
    ///
    /// When a `ClusterLoadBalancer` is active for the app, replacement workers boot on an
    /// alternate loopback slot port, pass readiness checks, receive traffic atomically, and
    /// only after draining in-flight connections is the old worker stopped.
    pub async fn reload(
        &mut self,
        target: &TargetSelector,
        timeout: Duration,
        stabilization_delay: Duration,
    ) -> Result<usize> {
        let targets: Vec<ReloadCandidate> = self
            .workers
            .iter()
            .filter(|w| matches_target(w, target))
            .map(|w| ReloadCandidate {
                old_id: w.id,
                app_name: w.app_name.clone(),
                instance_idx: w.instance_index,
                old_port: w.config.target_port,
                config: w.config.clone(),
            })
            .collect();

        if targets.is_empty() {
            bail!("No workers found for target: {}", target);
        }

        let mut reloaded_count = 0usize;
        let mut failed_errors = Vec::new();

        for candidate in targets {
            let app_name = candidate.app_name.clone();
            let old_id = candidate.old_id;
            match self
                .reload_single_worker(candidate, timeout, stabilization_delay)
                .await
            {
                Ok(_) => reloaded_count += 1,
                Err(reason) => {
                    error!(
                        "[app: {}] Reload aborted for worker #{}: {}",
                        app_name, old_id, reason
                    );
                    failed_errors.push(format!("{}#{}: {}", app_name, old_id, reason));
                }
            }
        }

        if reloaded_count == 0 {
            bail!("Reload failed for {}: {}", target, failed_errors.join("; "));
        }

        if let Some(ref alerts) = self.alert_manager {
            alerts.send(AlertEvent::ReloadSuccess {
                app: format!("{}", target),
                count: reloaded_count,
            });
        }

        if !failed_errors.is_empty() {
            bail!(
                "Partial reload for {} ({} succeeded, {} failed): {}",
                target,
                reloaded_count,
                failed_errors.len(),
                failed_errors.join("; ")
            );
        }

        Ok(reloaded_count)
    }

    async fn reload_single_worker(
        &mut self,
        candidate: ReloadCandidate,
        timeout: Duration,
        stabilization_delay: Duration,
    ) -> Result<u32, String> {
        let mut config = candidate.config;
        let has_balancer = self.cluster_balancers.contains_key(&candidate.app_name);

        if has_balancer {
            let used_ports = self.used_worker_ports();
            // Anchor base_port to the original app config so previous slot swaps never shift it.
            let base_port = self
                .apps
                .get(&candidate.app_name)
                .map(effective_base_port)
                .unwrap_or_else(|| effective_base_port(&config));
            let instances = config.instances.max(1);
            let new_port = pick_replacement_port(
                candidate.old_port,
                base_port,
                instances,
                candidate.instance_idx,
                &used_ports,
            )
            .ok_or_else(|| {
                format!(
                    "No free loopback replacement port available near base port {}",
                    base_port
                )
            })?;
            config.target_port = Some(new_port);
        }

        let new_id = self.next_id;
        self.next_id += 1;
        let target_port = config.target_port;

        info!(
            "Rolling reload: spawning replacement worker #{} for app '{}' (index {}, port {:?})",
            new_id, candidate.app_name, candidate.instance_idx, target_port
        );

        let mut new_worker = Worker::new(
            new_id,
            candidate.app_name.clone(),
            candidate.instance_idx,
            config,
            self.log_hub.clone(),
        );

        new_worker
            .spawn()
            .await
            .map_err(|e| format!("failed to spawn replacement worker: {}", e))?;

        let probe_port = if has_balancer { target_port } else { None };
        if let Err(reason) =
            wait_worker_ready(&mut new_worker, stabilization_delay, probe_port, timeout).await
        {
            let _ = new_worker.stop(timeout).await;
            tokio::time::sleep(Duration::from_millis(20)).await;
            let stderr_tail: Vec<String> = self
                .log_hub
                .get_recent(Some(&candidate.app_name), 30)
                .into_iter()
                .filter(|e| e.worker_id == new_id && e.stream == "err")
                .map(|e| e.message)
                .collect();
            let full_reason = if stderr_tail.is_empty() {
                reason
            } else {
                let tail_start = stderr_tail.len().saturating_sub(5);
                format!(
                    "{} | stderr: {}",
                    reason,
                    stderr_tail[tail_start..].join(" | ")
                )
            };
            self.event_journal.record_event(
                &candidate.app_name,
                Some(new_id),
                EventType::HealthcheckFailed,
                &full_reason,
            );
            return Err(full_reason);
        }

        self.cutover_and_drain(
            &candidate.app_name,
            candidate.old_id,
            candidate.old_port,
            new_worker,
            timeout,
        )
        .await;

        self.event_journal.record_event(
            &candidate.app_name,
            Some(new_id),
            EventType::Reloaded,
            &format!(
                "Rolling reload replaced worker #{} with #{} (port {:?})",
                candidate.old_id, new_id, target_port
            ),
        );

        Ok(new_id)
    }

    async fn cutover_and_drain(
        &mut self,
        app_name: &str,
        old_id: u32,
        old_port: Option<u16>,
        new_worker: Worker,
        timeout: Duration,
    ) {
        // Mark old worker Stopping so update_cluster_proxy_upstreams excludes it immediately
        if let Some(old) = self.workers.iter_mut().find(|w| w.id == old_id) {
            old.status = ProcessStatus::Stopping;
        }
        self.workers.push(new_worker);
        self.update_cluster_proxy_upstreams(app_name).await;

        if let (Some(balancer), Some(port)) = (self.get_cluster_balancer(app_name), old_port) {
            if !balancer.wait_for_drain(port, timeout).await {
                warn!(
                    "[app: {}] Drain timeout ({:?}) expired on port {}; stopping old worker #{}",
                    app_name, timeout, port, old_id
                );
            }
        }

        if let Some(pos) = self.workers.iter().position(|w| w.id == old_id) {
            let mut old_worker = self.workers.remove(pos);
            // Await stop after drain so the old slot port is released before the next reload.
            if let Err(e) = old_worker.stop(timeout).await {
                warn!(
                    "[app: {}] Failed to stop old worker #{} cleanly: {}",
                    app_name, old_id, e
                );
            }
        }
    }

    fn used_worker_ports(&self) -> HashSet<u16> {
        self.workers
            .iter()
            .filter(|w| {
                matches!(
                    w.status,
                    ProcessStatus::Online | ProcessStatus::Stopping | ProcessStatus::Restarting
                )
            })
            .filter_map(|w| w.config.target_port)
            .collect()
    }
}

fn pick_replacement_port(
    old_port: Option<u16>,
    base_port: u16,
    instances: usize,
    instance_idx: usize,
    used_ports: &HashSet<u16>,
) -> Option<u16> {
    let slot_a = base_port.checked_add(instance_idx as u16)?;
    let slot_b = base_port.checked_add((instances.max(1) + instance_idx) as u16)?;
    let preferred = if old_port == Some(slot_a) {
        [slot_b, slot_a]
    } else {
        [slot_a, slot_b]
    };

    for candidate in preferred {
        if old_port != Some(candidate)
            && !used_ports.contains(&candidate)
            && is_port_available(candidate)
        {
            return Some(candidate);
        }
    }

    (base_port..=base_port.saturating_add(PORT_SCAN_WINDOW)).find(|&candidate| {
        old_port != Some(candidate)
            && !used_ports.contains(&candidate)
            && is_port_available(candidate)
    })
}

fn is_port_available(port: u16) -> bool {
    TcpListener::bind(("127.0.0.1", port)).is_ok()
}

async fn wait_worker_ready(
    worker: &mut Worker,
    stabilization_delay: Duration,
    fallback_tcp_port: Option<u16>,
    timeout: Duration,
) -> Result<(), String> {
    if !stabilization_delay.is_zero() {
        tokio::time::sleep(stabilization_delay).await;
    }

    if let Ok(Some(status)) = worker.try_wait().await {
        return Err(format!(
            "Replacement worker crashed immediately during reload (status: {})",
            status
        ));
    }

    if let Some(ref hc) = worker.config.health_check {
        return crate::health::probe_worker_readiness_detail(worker, hc)
            .await
            .map_err(|detail| format!("Readiness probe failed during rolling reload: {}", detail));
    }

    if let Some(port) = fallback_tcp_port {
        let deadline = Instant::now() + timeout;
        loop {
            if let Ok(Some(status)) = worker.try_wait().await {
                return Err(format!(
                    "Replacement worker exited before listening on port {} (status: {})",
                    port, status
                ));
            }
            if crate::health::probe_tcp(port, TCP_PROBE_TIMEOUT).await {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "Timed out waiting for replacement worker TCP readiness on port {}",
                    port
                ));
            }
            tokio::time::sleep(TCP_PROBE_INTERVAL).await;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ExecMode;
    use std::collections::HashMap;

    fn sample_config(
        listen_port: Option<u16>,
        target_port: Option<u16>,
        internal_port_base: Option<u16>,
    ) -> ProcessConfig {
        ProcessConfig {
            name: "api".to_string(),
            script: "node".to_string(),
            args: vec![],
            cwd: None,
            exec_mode: ExecMode::Cluster,
            instances: 1,
            autorestart: true,
            max_restarts: 5,
            restart_delay_ms: 100,
            max_memory_restart: None,
            watch: false,
            watch_paths: vec![],
            watch_ignore: vec![],
            env: HashMap::new(),
            interpreter: None,
            out_log: None,
            err_log: None,
            cron: None,
            cron_timezone: None,
            user: None,
            group: None,
            cgroup_memory_max: None,
            cgroup_cpu_max: None,
            cgroup_pids_max: None,
            listen_port,
            target_port,
            cluster_proxy: Some(true),
            internal_port_base,
            idle_timeout_secs: None,
            idle_mode: None,
            log_rotate_max_size: None,
            log_rotate_keep: None,
            log_compress: true,
            health_check: None,
        }
    }

    #[test]
    fn test_effective_base_port_and_pick_replacement_port_ping_pong() {
        assert_eq!(
            effective_base_port(&sample_config(Some(8080), Some(18080), None)),
            18080
        );
        assert_eq!(
            effective_base_port(&sample_config(Some(8080), Some(18080), Some(19000))),
            19000
        );
        assert_eq!(
            effective_base_port(&sample_config(Some(8080), None, None)),
            8081
        );

        // Bind ephemeral ports to pick an unused base pair reliably
        let probe_a = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let base_port = probe_a.local_addr().unwrap().port();
        drop(probe_a);
        let slot_b = base_port + 1;
        let used = HashSet::from([base_port]);
        let next = pick_replacement_port(Some(base_port), base_port, 1, 0, &used);
        assert_eq!(next, Some(slot_b));

        let used_b = HashSet::from([slot_b]);
        let back = pick_replacement_port(Some(slot_b), base_port, 1, 0, &used_b);
        assert_eq!(back, Some(base_port));
    }
}
