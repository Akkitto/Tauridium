use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    path::{Path, PathBuf},
};

const VERSION: u32 = 1;
const MAX_FILE_BYTES: u64 = 512 * 1024;
const MAX_PATH_BYTES: usize = 4096;

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SavedDownload {
    filename: String,
    path: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SavedHistory {
    version: u32,
    entries: Vec<SavedDownload>,
}

impl SavedDownload {
    pub(super) fn new(filename: &str, path: Option<&Path>) -> Self {
        Self {
            filename: filename.to_owned(),
            path: path
                .and_then(Path::to_str)
                .filter(|value| valid_path_text(value))
                .map(str::to_owned),
        }
    }

    pub(super) fn into_fields(self) -> (String, Option<PathBuf>) {
        let filename = crate::download_notifications::completion_filename(None, &self.filename);
        let path = self
            .path
            .filter(|value| valid_path_text(value))
            .map(PathBuf::from);
        let path = path.filter(|path| {
            path.is_absolute()
                && path.file_name().is_some()
                && crate::download_notifications::completion_filename(Some(path), "") == filename
        });
        (filename, path)
    }
}

fn valid_path_text(value: &str) -> bool {
    value.len() <= MAX_PATH_BYTES && !value.chars().any(char::is_control)
}

fn invalid_store() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid recent downloads file")
}

fn open_regular(path: &Path, write: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(write);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(invalid_store());
        }
    }
    if !metadata.is_file() || metadata.len() > MAX_FILE_BYTES {
        return Err(invalid_store());
    }
    Ok(file)
}

// A separate file keeps the lease stable when atomic replacement changes
// the history file's inode. It is empty and only created for opted-in storage.
pub(super) fn lease(path: &Path) -> io::Result<File> {
    let lock = path.with_extension("lock");
    let file = match crate::private_file::create(&lock) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => open_regular(&lock, true)?,
        Err(error) => return Err(error),
    };
    file.try_lock().map_err(io::Error::other)?;
    Ok(file)
}

pub(super) fn load(path: &Path) -> io::Result<Option<Vec<SavedDownload>>> {
    let file = match open_regular(path, false) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(invalid_store());
    }
    let history: SavedHistory = serde_json::from_slice(&bytes).map_err(|_| invalid_store())?;
    if history.version != VERSION || history.entries.len() > super::LIMIT {
        return Err(invalid_store());
    }
    Ok(Some(history.entries))
}

pub(super) fn save(path: &Path, entries: Vec<SavedDownload>) -> io::Result<()> {
    let bytes = serde_json::to_vec(&SavedHistory {
        version: VERSION,
        entries,
    })?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(invalid_store());
    }
    crate::private_file::write(path, &bytes)
}

pub(super) fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn loading_rejects_symbolic_links_without_touching_the_target() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("target");
        let link = root.path().join("history");
        fs::write(&target, b"private fixture").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(load(&link).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"private fixture");
    }

    #[test]
    fn loading_rejects_oversized_and_unknown_version_files() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("history");
        assert!(load(&path).unwrap().is_none());
        fs::File::create(&path)
            .unwrap()
            .set_len(MAX_FILE_BYTES + 1)
            .unwrap();
        assert!(load(&path).is_err());
        fs::write(&path, br#"{"version":2,"entries":[]}"#).unwrap();
        assert!(load(&path).is_err());
    }
}
