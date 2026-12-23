//! The files behind a copy and paste: listing local ones, reading them, and storing received ones.
use rsrdp_core::paths::safe_component;
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

/// The longest name, directories included, that the protocol carries, in UTF-16 units.
const LONGEST: usize = 259;

/// Listing stops here, so that copying a huge tree cannot stall the client.
const MOST: usize = 10_000;

/// A copied file or directory, or something inside a copied directory.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    /// The `\`-separated directories between the copy and this entry.
    pub parent: Option<String>,
    pub size: u64,
    pub directory: bool,
}

/// Every copied path and its contents, parents before children. Names Windows cannot hold and
/// links to directories are left out.
pub fn list(roots: &[PathBuf]) -> Vec<Entry> {
    let mut found = Vec::new();
    for root in roots {
        visit(root, None, &mut found);
    }
    found
}

fn visit(path: &Path, parent: Option<&str>, found: &mut Vec<Entry>) {
    let Some(entry) = entry(path, parent) else { return };
    let inner = match &entry.parent {
        Some(parent) => format!("{parent}\\{}", entry.name),
        None => entry.name.clone(),
    };
    // An entry the protocol would drop must not be listed, or later ones would be misnumbered.
    if found.len() >= MOST || inner.encode_utf16().count() > LONGEST {
        return;
    }
    let directory = entry.directory;
    found.push(entry);
    if directory {
        children(path, &inner, found);
    }
}

fn entry(path: &Path, parent: Option<&str>) -> Option<Entry> {
    let name = path.file_name()?.to_str().filter(|n| safe_component(n))?.to_owned();
    let link = fs::symlink_metadata(path).ok()?.is_symlink();
    let data = fs::metadata(path).ok()?;
    if !data.is_file() && (!data.is_dir() || link) {
        return None;
    }
    let size = if data.is_file() { data.len() } else { 0 };
    Some(Entry { path: path.into(), name, parent: parent.map(Into::into), size, directory: data.is_dir() })
}

fn children(path: &Path, parent: &str, found: &mut Vec<Entry>) {
    let Ok(read) = fs::read_dir(path) else { return };
    let mut paths: Vec<_> = read.filter_map(|e| Some(e.ok()?.path())).collect();
    paths.sort();
    for child in paths {
        visit(&child, Some(parent), found);
    }
}

/// Reads up to `length` bytes from `position`; fewer only at the end of the file.
pub fn read_range(path: &Path, position: u64, length: u32) -> io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(position))?;
    let mut data = Vec::new();
    file.take(length.into()).read_to_end(&mut data)?;
    Ok(data)
}

/// Where `parts` belongs under `root`, refusing names that could lead elsewhere.
fn inside(root: &Path, parts: &[&str]) -> io::Result<PathBuf> {
    if parts.is_empty() || !parts.iter().all(|p| safe_component(p)) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "unsafe file name"));
    }
    Ok(parts.iter().fold(root.to_path_buf(), |path, part| path.join(part)))
}

pub fn create_directory(root: &Path, parts: &[&str]) -> io::Result<()> {
    fs::create_dir_all(inside(root, parts)?)
}

/// A new file under `root`; an existing one is never overwritten.
pub fn create_file(root: &Path, parts: &[&str]) -> io::Result<File> {
    let path = inside(root, parts)?;
    fs::create_dir_all(path.parent().unwrap_or(root))?;
    File::create_new(path)
}

/// Where received files wait to be pasted.
pub fn staging() -> Option<PathBuf> {
    let cache = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
    let cache = cache.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".cache")))?;
    Some(cache.join("rsrdp-client/clipboard"))
}

/// A new empty directory under `staging`, private to this user.
pub fn new_batch(staging: &Path) -> io::Result<PathBuf> {
    fs::create_dir_all(staging)?;
    Ok(tempfile::Builder::new().prefix("paste-").tempdir_in(staging)?.keep())
}

pub fn clear(staging: &Path) {
    let _ = fs::remove_dir_all(staging);
}
