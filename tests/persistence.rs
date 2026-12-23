use rsrdp_core::{
    certs::{KnownHostsStore, Trust},
    config::AppConfig,
};
use rsrdp_platform::paths::{Paths, load, save};

#[test]
fn replace_config_and_restore_trust() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let paths = Paths::new(dir.path(), dir.path());
    let mut text = String::new();
    save(&paths.config, "previous contents")?;
    save(&paths.config, &AppConfig::default().encode()?)?;
    load(&paths.config, &mut text)?;
    assert_eq!(AppConfig::parse(&text)?, AppConfig::default());
    let mut hosts = KnownHostsStore::default();
    hosts.trust("test:3389", b"cert");
    save(&paths.known_hosts, &hosts.encode()?)?;
    load(&paths.known_hosts, &mut text)?;
    let restored = KnownHostsStore::parse(&text)?;
    assert_eq!(restored.evaluate("test:3389", b"cert"), Trust::Match);
    Ok(())
}
#[cfg(target_os = "linux")]
mod linux_drives;
#[cfg(windows)]
mod windows_drives;

/// `cargo test -p rsrdp-platform -- --ignored` with a keyring service running.
#[test]
#[ignore = "writes to the real OS keyring"]
fn keyring_round_trip() {
    use rsrdp_platform::credentials;
    let id = uuid::Uuid::new_v4();
    credentials::save(id, "first").unwrap();
    credentials::save(id, "p@ss wörd").unwrap();
    assert_eq!(credentials::load(id).unwrap(), "p@ss wörd");
    credentials::forget(id).unwrap();
    assert!(credentials::load(id).is_err());
}

#[test]
#[cfg(unix)]
fn copied_folders_are_listed_read_and_recreated() {
    use rsrdp_platform::clipboard_files::{create_file, list, read_range};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("docs");
    std::fs::create_dir_all(root.join("sub")).unwrap();
    std::fs::write(root.join("sub/a.txt"), b"abcdef").unwrap();
    std::fs::write(root.join("bad:name"), b"x").unwrap();
    std::fs::write(root.join("x".repeat(255)), b"x").unwrap();
    std::os::unix::fs::symlink(dir.path(), root.join("loop")).unwrap();
    let found = list(std::slice::from_ref(&root));
    let names: Vec<_> = found.iter().map(|e| (e.parent.as_deref(), e.name.as_str())).collect();
    assert_eq!(names, [(None, "docs"), (Some("docs"), "sub"), (Some("docs\\sub"), "a.txt")]);
    assert_eq!(read_range(&found[2].path, 4, 64).unwrap(), b"ef");
    assert!(create_file(dir.path(), &["..", "escape"]).is_err());
    assert!(create_file(dir.path(), &["docs", "sub", "a.txt"]).is_err(), "nothing is overwritten");
}
