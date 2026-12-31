use crate::model::HealthCheckConfig;
use crate::process::Worker;
use reqwest::Client;
use std::time::Duration;
use tokio::net::TcpStream;
use tracing::{debug, warn};

fn is_loopback_url(url: &str) -> bool {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
        .unwrap_or(url);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let host = if let Some(after_bracket) = authority.strip_prefix('[') {
        after_bracket.split(']').next().unwrap_or(after_bracket)
    } else {
        authority.split(':').next().unwrap_or(authority)
    };
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

fn build_probe_client(url: &str, timeout: Duration) -> Result<Client, reqwest::Error> {
    let mut builder = Client::builder().timeout(timeout);
    if is_loopback_url(url) {
        builder = builder.no_proxy();
    }
    builder.build()
}

/// Probes an HTTP endpoint and returns `Ok(())` on 2xx or a diagnostic error string otherwise.
pub async fn probe_http_detail(url: &str, client: &Client) -> Result<(), String> {
    match client.get(url).send().await {
        Ok(resp) if resp.status().is_success() => Ok(()),
        Ok(resp) => Err(format!("GET {} returned HTTP {}", url, resp.status())),
        Err(e) => {
            debug!("HTTP health check probe failed for {}: {}", url, e);
            Err(format!("GET {} failed: {}", url, e))
        }
    }
}

/// Probes an HTTP endpoint and returns true if status is 2xx.
pub async fn probe_http(url: &str, timeout: Duration) -> bool {
    let client = match build_probe_client(url, timeout) {
        Ok(c) => c,
        Err(_) => return false,
    };

    probe_http_detail(url, &client).await.is_ok()
}

/// Probes a TCP port on localhost and returns true if connection is accepted.
pub async fn probe_tcp(port: u16, timeout: Duration) -> bool {
    matches!(
        tokio::time::timeout(
            timeout,
            TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port))
        )
        .await,
        Ok(Ok(_))
    )
}

/// Probes a worker for readiness according to its `HealthCheckConfig`.
/// Retries up to `max_retries`, fails fast if the worker exits, and returns the last error.
pub async fn probe_worker_readiness_detail(
    worker: &Worker,
    hc: &HealthCheckConfig,
) -> Result<(), String> {
    let timeout = Duration::from_secs(hc.timeout_secs.max(1));
    let retries = hc.max_retries.max(1);
    let interval = Duration::from_millis((hc.interval_secs * 1000).max(200));

    let port_val = worker
        .config
        .target_port
        .or(worker.config.listen_port)
        .unwrap_or(8080);

    let resolved_url = hc.http_path.as_ref().map(|path_template| {
        path_template
            .replace("{port}", &port_val.to_string())
            .replace("{worker_id}", &worker.id.to_string())
            .replace("{instance_index}", &worker.instance_index.to_string())
    });

    let client = match resolved_url.as_deref() {
        Some(url) => Some(
            build_probe_client(url, timeout)
                .map_err(|e| format!("failed to build HTTP health probe client: {}", e))?,
        ),
        None => None,
    };

    let mut last_error = String::from("readiness probe did not pass");

    for attempt in 1..=retries {
        if let Ok(Some(status)) = worker.try_wait().await {
            return Err(format!(
                "replacement worker exited before becoming ready (status: {}, last probe: {})",
                status, last_error
            ));
        }

        let mut errors = Vec::new();

        if let (Some(url), Some(ref client)) = (resolved_url.as_deref(), &client) {
            if let Err(err) = probe_http_detail(url, client).await {
                errors.push(err);
            }
        }

        if let Some(port) = hc.tcp_port {
            if !probe_tcp(port, timeout).await {
                errors.push(format!("TCP probe to 127.0.0.1:{} failed", port));
            }
        }

        if errors.is_empty() {
            debug!(
                "[app: {}] Worker #{} passed readiness probe on attempt {}/{}",
                worker.app_name, worker.id, attempt, retries
            );
            return Ok(());
        }

        last_error = errors.join("; ");
        warn!(
            "[app: {}] Worker #{} failed readiness probe attempt {}/{}: {}",
            worker.app_name, worker.id, attempt, retries, last_error
        );

        if attempt < retries {
            tokio::time::sleep(interval).await;
        }
    }

    Err(format!(
        "readiness probe failed after {} attempt(s): {}",
        retries, last_error
    ))
}

/// Probes a worker for readiness according to its `HealthCheckConfig`.
/// Retries up to `max_retries` with brief delays between attempts.
pub async fn probe_worker_readiness(worker: &Worker, hc: &HealthCheckConfig) -> bool {
    probe_worker_readiness_detail(worker, hc).await.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn test_tcp_probe() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        assert!(probe_tcp(port, Duration::from_millis(500)).await);
        // Non-existent port
        assert!(!probe_tcp(1, Duration::from_millis(100)).await);
    }

    #[test]
    fn test_is_loopback_url() {
        assert!(is_loopback_url("http://127.0.0.1:8080/healthz"));
        assert!(is_loopback_url("http://localhost:3000/"));
        assert!(is_loopback_url("https://[::1]:8443/ready"));
        assert!(!is_loopback_url("https://example.com/healthz"));
        assert!(!is_loopback_url("http://127.0.0.1.evil.com/healthz"));
        assert!(!is_loopback_url("http://localhost.example.com/healthz"));
    }

    #[tokio::test]
    async fn test_probe_http_detail_reports_status_code() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 512];
                let _ = stream.read(&mut buf).await;
                let _ = stream
                    .write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\n\r\nfail")
                    .await;
            }
        });

        let url = format!("http://127.0.0.1:{}/healthz", port);
        let client = build_probe_client(&url, Duration::from_secs(1)).unwrap();
        let err = probe_http_detail(&url, &client).await.unwrap_err();
        assert!(err.contains("HTTP 503"), "unexpected error: {err}");
    }
}
