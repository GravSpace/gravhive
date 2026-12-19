use crate::deploy::{validate_safe_arg, DeployTarget};
use anyhow::{bail, Context, Result};
use colored::*;
use jiff::Timestamp;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const DEFAULT_KEEP_RELEASES: usize = 3;

/// Atomically replaces symlink `link_path` so it points to `target_dir`.
///
/// Refuses to overwrite a non-symlink file or real directory at `link_path`.
pub fn atomic_swap_symlink(link_path: &Path, target_dir: &Path) -> Result<()> {
    if let Ok(meta) = fs::symlink_metadata(link_path) {
        if !meta.file_type().is_symlink() {
            bail!(
                "Refusing to replace non-symlink path '{}' with release symlink",
                link_path.display()
            );
        }
    }

    let parent = link_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let fname = link_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("current");
    let tmp_link = parent.join(format!(".{}.tmp.{}", fname, std::process::id()));
    let _ = fs::remove_file(&tmp_link);

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target_dir, &tmp_link).with_context(|| {
            format!(
                "Failed to create temporary symlink '{}' -> '{}'",
                tmp_link.display(),
                target_dir.display()
            )
        })?;
    }
    #[cfg(not(unix))]
    {
        bail!("Atomic symlink release swap is currently supported on Unix platforms only");
    }

    // POSIX rename(2) atomically swaps symlink entries on both Linux and macOS
    if let Err(e) = fs::rename(&tmp_link, link_path) {
        let _ = fs::remove_file(&tmp_link);
        return Err(e).with_context(|| {
            format!(
                "Failed to atomically swap symlink '{}' -> '{}'",
                link_path.display(),
                target_dir.display()
            )
        });
    }
    Ok(())
}

/// Removes oldest release directories beyond `keep`, never deleting `protected` targets.
pub fn prune_old_releases(
    releases_dir: &Path,
    keep: usize,
    protected: &[PathBuf],
) -> Result<usize> {
    if !releases_dir.is_dir() {
        return Ok(0);
    }

    let mut entries: Vec<PathBuf> = fs::read_dir(releases_dir)
        .with_context(|| format!("Failed to read releases dir '{}'", releases_dir.display()))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();

    entries.sort_by(|a, b| a.file_name().cmp(&b.file_name()));

    let keep_count = keep.max(1);
    if entries.len() <= keep_count {
        return Ok(0);
    }

    let removable = entries.len() - keep_count;
    let mut removed = 0usize;
    for path in entries.into_iter().take(removable) {
        let is_protected = protected
            .iter()
            .any(|p| p == &path || p.file_name() == path.file_name());
        if is_protected {
            continue;
        }
        if fs::remove_dir_all(&path).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

pub fn execute_local_zero_downtime(target: &DeployTarget) -> Result<()> {
    validate_safe_arg(&target.path, "path")?;
    validate_safe_arg(&target.git_ref, "git_ref")?;
    if let Some(ref app) = target.app {
        validate_safe_arg(app, "app")?;
    }

    let base_dir = PathBuf::from(&target.path);
    let releases_dir = base_dir.join("releases");
    let current_link = base_dir.join("current");
    fs::create_dir_all(&releases_dir).with_context(|| {
        format!(
            "Failed to create releases directory '{}'",
            releases_dir.display()
        )
    })?;

    let prev_target = fs::read_link(&current_link).ok();
    let release_id = format!("{:020}", Timestamp::now().as_nanosecond());
    let release_dir = releases_dir.join(&release_id);
    fs::create_dir_all(&release_dir)?;

    println!(
        "{} Preparing release '{}'",
        "📦".cyan(),
        release_dir.display().to_string().bold()
    );

    if let Err(e) = prepare_and_build_local(target, &base_dir, &release_dir) {
        let _ = fs::remove_dir_all(&release_dir);
        return Err(e);
    }

    atomic_swap_symlink(&current_link, &release_dir)?;
    println!(
        "{} Atomically switched 'current' -> releases/{}",
        "⇄".cyan().bold(),
        release_id
    );

    if let Some(ref post) = target.post_deploy {
        if let Err(e) = run_shell_hook("post-deploy", post, &current_link) {
            rollback_symlink(&current_link, prev_target.as_deref());
            return Err(e);
        }
    }

    if let Some(ref app) = target.app {
        if let Err(e) = run_local_reload(app, target.reload_timeout_ms, target.reload_delay_ms) {
            rollback_symlink(&current_link, prev_target.as_deref());
            return Err(e);
        }
    }

    let mut protected = vec![release_dir];
    if let Some(prev) = prev_target {
        protected.push(prev);
    }
    let keep = target.keep_releases.unwrap_or(DEFAULT_KEEP_RELEASES);
    let pruned = prune_old_releases(&releases_dir, keep, &protected)?;
    if pruned > 0 {
        println!("{} Pruned {} old release(s)", "🧹".dimmed(), pruned);
    }
    Ok(())
}

pub fn execute_remote_zero_downtime(target: &DeployTarget) -> Result<()> {
    validate_safe_arg(&target.path, "path")?;
    validate_safe_arg(&target.git_ref, "git_ref")?;
    if let Some(ref h) = target.host {
        validate_safe_arg(h, "host")?;
    }
    if let Some(ref u) = target.user {
        validate_safe_arg(u, "user")?;
    }
    if let Some(ref app) = target.app {
        validate_safe_arg(app, "app")?;
    }
    if let Some(ref repo) = target.repo {
        validate_safe_arg(repo, "repo")?;
    }

    let host = target.host.as_deref().unwrap_or("localhost");
    let ssh_target = match target.user {
        Some(ref u) => format!("{}@{}", u, host),
        None => host.to_string(),
    };
    let script = build_remote_zero_downtime_script(target);

    println!(
        "{} Running zero-downtime deploy via SSH on {}",
        "🔗".cyan(),
        ssh_target.bold()
    );
    let status = Command::new("ssh")
        .arg(&ssh_target)
        .arg(&script)
        .status()
        .with_context(|| format!("SSH zero-downtime deploy failed for host {}", ssh_target))?;
    if !status.success() {
        bail!("Remote zero-downtime deploy exited with status: {}", status);
    }
    Ok(())
}

fn prepare_and_build_local(
    target: &DeployTarget,
    base_dir: &Path,
    release_dir: &Path,
) -> Result<()> {
    let source_dir = base_dir.join("source");
    if source_dir.is_dir() {
        let src_arg = format!("{}/.", source_dir.display());
        let status = Command::new("cp")
            .arg("-a")
            .arg(&src_arg)
            .arg(release_dir)
            .status()
            .with_context(|| "Failed to copy source directory into release")?;
        if !status.success() {
            bail!("Copying source directory exited with status: {}", status);
        }
    } else if let Some(ref repo) = target.repo {
        validate_safe_arg(repo, "repo")?;
        let branch = target
            .git_ref
            .strip_prefix("origin/")
            .unwrap_or(&target.git_ref);
        let status = Command::new("git")
            .args(["clone", "--depth", "1", "--branch", branch, repo])
            .arg(release_dir)
            .status()
            .with_context(|| "Failed to clone repository into release directory")?;
        if !status.success() {
            bail!("git clone failed with status: {}", status);
        }
    } else {
        bail!(
            "Zero-downtime deploy requires either '{}/source' directory or 'repo' configured",
            base_dir.display()
        );
    }

    let shared_env = base_dir.join("shared").join(".env");
    if shared_env.is_file() {
        let rel_env = release_dir.join(".env");
        let _ = fs::remove_file(&rel_env);
        #[cfg(unix)]
        std::os::unix::fs::symlink(&shared_env, &rel_env)?;
    }

    if let Some(ref pre) = target.pre_deploy {
        run_shell_hook("pre-deploy", pre, release_dir)?;
    }
    if let Some(ref build) = target.build_cmd {
        run_shell_hook("build", build, release_dir)?;
    }
    Ok(())
}

fn run_shell_hook(label: &str, cmd: &str, cwd: &Path) -> Result<()> {
    println!("{} Running {} hook: {}", "⚡".yellow(), label, cmd.dimmed());
    let status = Command::new("sh")
        .arg("-c")
        .arg(cmd)
        .current_dir(cwd)
        .status()
        .with_context(|| format!("Failed to run {} hook", label))?;
    if !status.success() {
        bail!("{} hook exited with status: {}", label, status);
    }
    Ok(())
}

fn run_local_reload(app: &str, timeout_ms: Option<u64>, delay_ms: Option<u64>) -> Result<()> {
    let exe = std::env::current_exe().with_context(|| "Failed to locate current ghive binary")?;
    let mut cmd = Command::new(exe);
    cmd.arg("reload").arg(app);
    if let Some(t) = timeout_ms {
        cmd.arg("--timeout").arg(t.to_string());
    }
    if let Some(d) = delay_ms {
        cmd.arg("--delay").arg(d.to_string());
    }
    println!(
        "{} Triggering zero-downtime reload for '{}'",
        "↻".cyan(),
        app
    );
    let status = cmd
        .status()
        .with_context(|| format!("Failed to execute reload for '{}'", app))?;
    if !status.success() {
        bail!(
            "Zero-downtime reload for '{}' failed with status: {}",
            app,
            status
        );
    }
    Ok(())
}

fn rollback_symlink(current_link: &Path, prev_target: Option<&Path>) {
    if let Some(prev) = prev_target {
        eprintln!(
            "{} Rolling back 'current' -> '{}'",
            "↩".yellow().bold(),
            prev.display()
        );
        let _ = atomic_swap_symlink(current_link, prev);
    }
}

fn build_remote_zero_downtime_script(target: &DeployTarget) -> String {
    let branch = target
        .git_ref
        .strip_prefix("origin/")
        .unwrap_or(&target.git_ref);
    let keep = target.keep_releases.unwrap_or(DEFAULT_KEEP_RELEASES).max(1);
    let mut s = format!(
        "set -eu; BASE=\"{}\"; RELEASES=\"$BASE/releases\"; CUR=\"$BASE/current\"; \
         mkdir -p \"$RELEASES\"; PREV=$(readlink \"$CUR\" 2>/dev/null || true); \
         REL=\"$RELEASES/$(date +%Y%m%d%H%M%S)\"; mkdir -p \"$REL\"; ",
        target.path
    );
    if let Some(ref repo) = target.repo {
        s.push_str(&format!(
            "git clone --depth 1 --branch \"{}\" \"{}\" \"$REL\"; ",
            branch, repo
        ));
    } else {
        s.push_str("cp -a \"$BASE/source/.\" \"$REL/\"; ");
    }
    s.push_str("[ ! -f \"$BASE/shared/.env\" ] || ln -sfn \"$BASE/shared/.env\" \"$REL/.env\"; ");
    if let Some(ref pre) = target.pre_deploy {
        s.push_str(&format!("(cd \"$REL\" && {}); ", pre));
    }
    if let Some(ref build) = target.build_cmd {
        s.push_str(&format!("(cd \"$REL\" && {}); ", build));
    }
    s.push_str("ln -sfn \"$REL\" \"$CUR.tmp\" && mv -Tf \"$CUR.tmp\" \"$CUR\"; ");
    if let Some(ref post) = target.post_deploy {
        s.push_str(&format!(
            "(cd \"$CUR\" && {}) || {{ [ -n \"$PREV\" ] && ln -sfn \"$PREV\" \"$CUR.tmp\" && mv -Tf \"$CUR.tmp\" \"$CUR\"; exit 1; }}; ",
            post
        ));
    }
    if let Some(ref app) = target.app {
        let mut reload_cmd = format!("ghive reload {}", app);
        if let Some(t) = target.reload_timeout_ms {
            reload_cmd.push_str(&format!(" --timeout {}", t));
        }
        if let Some(d) = target.reload_delay_ms {
            reload_cmd.push_str(&format!(" --delay {}", d));
        }
        s.push_str(&format!(
            "({}) || {{ [ -n \"$PREV\" ] && ln -sfn \"$PREV\" \"$CUR.tmp\" && mv -Tf \"$CUR.tmp\" \"$CUR\"; exit 1; }}; ",
            reload_cmd
        ));
    }
    s.push_str(&format!(
        "ls -1dt \"$RELEASES\"/* 2>/dev/null | tail -n +{} | xargs -r rm -rf",
        keep + 1
    ));
    s
}
