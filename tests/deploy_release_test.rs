use gravhive::deploy::DeployTarget;
use gravhive::deploy_release::{
    atomic_swap_symlink, execute_local_zero_downtime, prune_old_releases,
};
use std::fs;
use std::path::{Path, PathBuf};

fn make_temp_root(label: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("ghive_{}_{}", label, rand::random::<u64>()));
    fs::create_dir_all(&root).unwrap();
    root
}

fn base_local_target(root: &Path) -> DeployTarget {
    DeployTarget {
        user: None,
        host: Some("local".to_string()),
        repo: None,
        path: root.to_string_lossy().into_owned(),
        git_ref: "main".to_string(),
        pre_deploy: None,
        post_deploy: None,
        zero_downtime: true,
        app: None,
        build_cmd: None,
        keep_releases: Some(2),
        reload_timeout_ms: None,
        reload_delay_ms: None,
    }
}

#[test]
fn test_atomic_swap_symlink_replaces_existing_symlink_target() {
    let root = make_temp_root("swap");
    let r1 = root.join("releases/r1");
    let r2 = root.join("releases/r2");
    fs::create_dir_all(&r1).unwrap();
    fs::create_dir_all(&r2).unwrap();
    let current = root.join("current");

    atomic_swap_symlink(&current, &r1).unwrap();
    assert_eq!(fs::read_link(&current).unwrap(), r1);

    atomic_swap_symlink(&current, &r2).unwrap();
    assert_eq!(fs::read_link(&current).unwrap(), r2);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn test_atomic_swap_symlink_refuses_real_directory() {
    let root = make_temp_root("swap_refuse");
    let current = root.join("current");
    let r1 = root.join("releases/r1");
    fs::create_dir_all(&current).unwrap();
    fs::create_dir_all(&r1).unwrap();

    assert!(atomic_swap_symlink(&current, &r1).is_err());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn test_prune_old_releases_keeps_recent_and_protected_targets() {
    let root = make_temp_root("prune");
    let releases = root.join("releases");
    let r1 = releases.join("1001");
    let r2 = releases.join("1002");
    let r3 = releases.join("1003");
    let r4 = releases.join("1004");
    for d in [&r1, &r2, &r3, &r4] {
        fs::create_dir_all(d).unwrap();
    }

    let removed = prune_old_releases(&releases, 2, &[r1.clone(), r4.clone()]).unwrap();
    assert_eq!(removed, 1);
    assert!(r1.exists(), "protected oldest release must be preserved");
    assert!(!r2.exists(), "unprotected old release should be removed");
    assert!(r3.exists(), "second newest release should remain");
    assert!(r4.exists(), "newest release should remain");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn test_local_zero_downtime_deploy_switches_current_and_prunes_old_releases() {
    let root = make_temp_root("zd_deploy");
    let source = root.join("source");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("version.txt"), "v1").unwrap();

    let mut target = base_local_target(&root);
    target.build_cmd = Some("cat version.txt > built.txt".to_string());

    execute_local_zero_downtime(&target).unwrap();
    let r1 = fs::read_link(root.join("current")).unwrap();
    assert_eq!(fs::read_to_string(r1.join("built.txt")).unwrap(), "v1");

    fs::write(source.join("version.txt"), "v2").unwrap();
    execute_local_zero_downtime(&target).unwrap();
    let r2 = fs::read_link(root.join("current")).unwrap();
    assert_ne!(r1, r2);
    assert_eq!(fs::read_to_string(r2.join("built.txt")).unwrap(), "v2");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn test_local_zero_downtime_deploy_rolls_back_on_post_deploy_failure() {
    let root = make_temp_root("zd_rollback");
    let source = root.join("source");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("version.txt"), "v1").unwrap();

    let mut target = base_local_target(&root);
    execute_local_zero_downtime(&target).unwrap();
    let r1 = fs::read_link(root.join("current")).unwrap();

    fs::write(source.join("version.txt"), "v2").unwrap();
    target.post_deploy = Some("exit 1".to_string());
    assert!(execute_local_zero_downtime(&target).is_err());

    let after = fs::read_link(root.join("current")).unwrap();
    assert_eq!(after, r1, "current symlink must roll back on failure");

    let _ = fs::remove_dir_all(&root);
}
