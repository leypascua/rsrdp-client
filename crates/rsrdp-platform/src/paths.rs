use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

pub struct Paths {
    pub config: PathBuf,
    pub known_hosts: PathBuf,
    pub bridge: PathBuf,
}

impl Paths {
    pub fn new(roaming: &Path, local: &Path) -> Self {
        let root = roaming.join("rsrdp-client");
        Self {
            config: root.join("config.toml"),
            known_hosts: root.join("known_hosts.toml"),
            bridge: local.join("rsrdp-client/transfer-bridge"),
        }
    }
}

#[cfg(windows)]
pub fn resolve(out: &mut Option<Paths>) -> io::Result<()> {
    let roaming = std::env::var_os("APPDATA").ok_or(io::ErrorKind::NotFound)?;
    let local = std::env::var_os("LOCALAPPDATA").ok_or(io::ErrorKind::NotFound)?;
    *out = Some(Paths::new(Path::new(&roaming), Path::new(&local)));
    Ok(())
}

#[cfg(not(windows))]
pub fn resolve(out: &mut Option<Paths>) -> io::Result<()> {
    let home = std::env::var_os("HOME").ok_or(io::ErrorKind::NotFound)?;
    let home = Path::new(&home);
    *out = Some(Paths::new(&home.join(".config"), &home.join(".local/share")));
    Ok(())
}

pub fn save(path: &Path, text: &str) -> io::Result<()> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(text.as_bytes())?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

pub fn load(path: &Path, text: &mut String) -> io::Result<()> {
    *text = fs::read_to_string(path)?;
    Ok(())
}
