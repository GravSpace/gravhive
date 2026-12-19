use gravhive::model::{ExecMode, HealthCheckConfig, ProcessConfig, TargetSelector};
use gravhive::process::ProcessManager;
use gravhive::ring_buffer::LogHub;
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::RwLock;

struct TestCleanup {
    root: PathBuf,
    pids: Vec<u32>,
}

impl TestCleanup {
    fn new(root: PathBuf) -> Self {
        fs::create_dir_all(&root).unwrap();
        Self {
            root,
            pids: Vec::new(),
        }
    }

    fn track(&mut self, mgr: &ProcessManager) {
        for item in mgr.list() {
            if item.pid > 0 && !self.pids.contains(&item.pid) {
                self.pids.push(item.pid);
            }
        }
    }
}

impl Drop for TestCleanup {
    fn drop(&mut self) {
        for &pid in &self.pids {
            let _ = nix::sys::signal::kill(
                nix::unistd::Pid::from_raw(pid as i32),
                nix::sys::signal::Signal::SIGKILL,
            );
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn free_port_block() -> (u16, u16) {
    use std::sync::atomic::AtomicU16;
    static NEXT_BASE: AtomicU16 = AtomicU16::new(41000);

    for _ in 0..100 {
        let p = NEXT_BASE.fetch_add(10, Ordering::Relaxed);
        let l0 = std::net::TcpListener::bind(("0.0.0.0", p));
        let l1 = std::net::TcpListener::bind(("127.0.0.1", p + 1));
        let l2 = std::net::TcpListener::bind(("127.0.0.1", p + 2));
        if let (Ok(_), Ok(_), Ok(_)) = (l0, l1, l2) {
            return (p, p + 1);
        }
    }
    panic!("Failed to find 3 consecutive free loopback ports");
}

fn write_http_app(path: &Path, version: &str, health_status: u16) {
    let body = format!(
        r#"#!/usr/bin/env python3
import http.server, os, signal, sys

port = int(os.environ["PORT"])

class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/healthz":
            self.send_response({health_status})
            self.end_headers()
            self.wfile.write(b"ok" if {health_status} == 200 else b"fail")
        else:
            self.send_response(200)
            self.end_headers()
            self.wfile.write(b"{version}")
    def log_message(self, *args):
        pass

server = http.server.ThreadingHTTPServer(("127.0.0.1", port), Handler)
signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
server.serve_forever()
"#
    );
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, body).unwrap();
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755)).unwrap();
    fs::rename(&tmp, path).unwrap();
}

fn make_app_config(name: &str, script: &Path, listen_port: u16, base_port: u16) -> ProcessConfig {
    ProcessConfig {
        name: name.to_string(),
        script: script.to_string_lossy().into_owned(),
        args: vec![],
        cwd: script.parent().map(PathBuf::from),
        exec_mode: ExecMode::Fork,
        instances: 1,
        autorestart: false,
        max_restarts: 5,
        restart_delay_ms: 50,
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
        listen_port: Some(listen_port),
        target_port: None,
        cluster_proxy: Some(true),
        internal_port_base: Some(base_port),
        idle_timeout_secs: None,
        idle_mode: None,
        log_rotate_max_size: None,
        log_rotate_keep: None,
        log_compress: true,
        health_check: Some(HealthCheckConfig {
            http_path: Some("http://127.0.0.1:{port}/healthz".to_string()),
            tcp_port: None,
            interval_secs: 1,
            timeout_secs: 1,
            max_retries: 5,
        }),
    }
}

async fn wait_http_body(port: u16, expected: &str) {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(1))
        .build()
        .unwrap();
    let url = format!("http://127.0.0.1:{}/", port);
    for _ in 0..40 {
        if let Ok(resp) = client.get(&url).send().await {
            if let Ok(text) = resp.text().await {
                if text == expected {
                    return;
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("Timed out waiting for '{}' on port {}", expected, port);
}

#[tokio::test]
async fn test_reload_fork_with_cluster_proxy_has_zero_failed_requests() {
    let mut cleanup = TestCleanup::new(
        std::env::temp_dir().join(format!("ghive_zd_reload_{}", rand::random::<u64>())),
    );
    let script = cleanup.root.join("server.py");
    write_http_app(&script, "v1", 200);

    let (listen_port, base_port) = free_port_block();
    let hub = LogHub::new(100);
    let manager = Arc::new(RwLock::new(ProcessManager::new(hub)));
    let cfg = make_app_config("horizon-demo", &script, listen_port, base_port);

    {
        let mut mgr = manager.write().await;
        mgr.start_app(cfg).await.expect("start_app failed");
        cleanup.track(&mgr);
    }
    wait_http_body(listen_port, "v1").await;

    // Continuously send requests while reload happens
    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_c = stop_flag.clone();
    let traffic_task = tokio::spawn(async move {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .build()
            .unwrap();
        let url = format!("http://127.0.0.1:{}/", listen_port);
        let mut ok_count = 0usize;
        let mut err_count = 0usize;
        while !stop_c.load(Ordering::Relaxed) {
            match client.get(&url).send().await {
                Ok(r) if r.status().is_success() => ok_count += 1,
                _ => err_count += 1,
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        (ok_count, err_count)
    });

    write_http_app(&script, "v2", 200);
    {
        let mut mgr = manager.write().await;
        let reloaded = mgr
            .reload(
                &TargetSelector::Name("horizon-demo".to_string()),
                Duration::from_secs(3),
                Duration::from_millis(150),
            )
            .await
            .expect("zero-downtime reload should succeed");
        cleanup.track(&mgr);
        assert_eq!(reloaded, 1);
    }

    wait_http_body(listen_port, "v2").await;
    stop_flag.store(true, Ordering::Relaxed);
    let (ok_count, err_count) = traffic_task.await.unwrap();
    assert!(ok_count > 0, "expected live traffic requests");
    assert_eq!(err_count, 0, "expected zero failed requests during reload");

    let mut mgr = manager.write().await;
    let _ = mgr
        .delete(&TargetSelector::All, Duration::from_secs(1))
        .await;
}

#[tokio::test]
async fn test_reload_aborts_and_keeps_old_worker_when_new_version_fails_healthcheck() {
    let mut cleanup = TestCleanup::new(
        std::env::temp_dir().join(format!("ghive_zd_fail_{}", rand::random::<u64>())),
    );
    let script = cleanup.root.join("server.py");
    write_http_app(&script, "v1", 200);

    let (listen_port, base_port) = free_port_block();
    let hub = LogHub::new(100);
    let mut mgr = ProcessManager::new(hub);
    let mut cfg = make_app_config("horizon-fail", &script, listen_port, base_port);
    if let Some(ref mut hc) = cfg.health_check {
        hc.max_retries = 2;
    }

    mgr.start_app(cfg).await.expect("start_app failed");
    cleanup.track(&mgr);
    wait_http_body(listen_port, "v1").await;

    write_http_app(&script, "v2-broken", 500);
    let res = mgr
        .reload(
            &TargetSelector::Name("horizon-fail".to_string()),
            Duration::from_secs(2),
            Duration::from_millis(150),
        )
        .await;
    let err = res
        .expect_err("reload must return Err when /healthz fails")
        .to_string();
    assert!(
        err.contains("HTTP 500"),
        "expected HTTP 500 healthcheck failure, got: {err}"
    );

    wait_http_body(listen_port, "v1").await;

    let _ = mgr
        .delete(&TargetSelector::All, Duration::from_secs(1))
        .await;
}

#[tokio::test]
async fn test_reload_dual_slot_port_never_collides_across_consecutive_reloads() {
    let mut cleanup = TestCleanup::new(
        std::env::temp_dir().join(format!("ghive_zd_slots_{}", rand::random::<u64>())),
    );
    let script = cleanup.root.join("server.py");
    write_http_app(&script, "v1", 200);

    let (listen_port, base_port) = free_port_block();
    let hub = LogHub::new(100);
    let mut mgr = ProcessManager::new(hub);
    let cfg = make_app_config("horizon-slots", &script, listen_port, base_port);

    mgr.start_app(cfg).await.expect("start_app failed");
    cleanup.track(&mgr);
    wait_http_body(listen_port, "v1").await;

    let expected_ports = [base_port + 1, base_port, base_port + 1];
    let mut prev_port = base_port;
    for (idx, version) in ["v2", "v3", "v4"].iter().enumerate() {
        write_http_app(&script, version, 200);
        let reloaded = mgr
            .reload(
                &TargetSelector::Name("horizon-slots".to_string()),
                Duration::from_secs(3),
                Duration::from_millis(150),
            )
            .await
            .expect("consecutive reload should succeed");
        cleanup.track(&mgr);
        assert_eq!(reloaded, 1);

        let balancer = mgr.get_cluster_balancer("horizon-slots").unwrap();
        let active_ports = balancer.get_upstreams().await;
        assert_eq!(active_ports, vec![expected_ports[idx]]);
        wait_http_body(listen_port, version).await;

        // Wait until the backgrounded SIGTERM finishes releasing the old slot port
        let mut freed = false;
        for _ in 0..100 {
            if std::net::TcpListener::bind(("127.0.0.1", prev_port)).is_ok() {
                freed = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            freed,
            "previous slot port {} was not released within 5s",
            prev_port
        );
        prev_port = active_ports[0];
    }

    let _ = mgr
        .delete(&TargetSelector::All, Duration::from_secs(1))
        .await;
}
