//! The saved browser profiles on disk: one folder each, named by its
//! `ProfileName`, in `domain::paths::profiles_dir`. The folders, and the two
//! above them, are open to the user only. Only real folders count: a link or
//! a file with a profile's name is not a profile.
//!
//! A profile in use is locked: an exclusive `flock` on its folder, held by
//! the session that uses it and inherited by the browser it starts. The
//! kernel drops it only once both are gone, so a browser left running by a
//! daemon that died still holds it, and `delete` refuses while anyone does.

use std::fmt;
use std::fs::{self, DirBuilder, File, Permissions, TryLockError};
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use domain::profiles::ProfileName;

/// The mode of every folder of the profiles: the user's alone.
const PRIVATE: u32 = 0o700;

/// Why a profile couldn't be made, found or deleted, in words for the user.
#[derive(Debug)]
pub enum StoreError {
    Exists(ProfileName),
    Missing(ProfileName),
    /// Its lock is held: a browser runs on it.
    InUse(ProfileName),
    Io(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Exists(name) => write!(f, "profile {name} exists already"),
            StoreError::Missing(name) => write!(f, "there is no profile {name}"),
            StoreError::InUse(name) => write!(
                f,
                "profile {name} is in use by an agent's browser; delete it once that agent's \
                 session has ended"
            ),
            StoreError::Io(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for StoreError {}

/// The folder that holds the profiles.
#[derive(Clone, Debug)]
pub struct ProfileStore {
    dir: PathBuf,
}

impl ProfileStore {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// The folder of profile `name`, whether or not it exists.
    pub fn folder(&self, name: &ProfileName) -> PathBuf {
        self.dir.join(name.as_str())
    }

    /// Whether profile `name` exists: a real folder.
    pub fn exists(&self, name: &ProfileName) -> bool {
        is_folder(&self.folder(name))
    }

    /// Makes profile `name`, empty.
    pub fn create(&self, name: &ProfileName) -> Result<PathBuf, StoreError> {
        let data = self.dir.parent().unwrap_or(&self.dir);
        if let Some(above) = data.parent() {
            fs::create_dir_all(above).map_err(|e| io_error(above, &e))?;
        }
        for dir in [data, &self.dir] {
            private_folder(dir).map_err(|e| io_error(dir, &e))?;
        }
        let folder = self.folder(name);
        match DirBuilder::new().mode(PRIVATE).create(&folder) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                return Err(StoreError::Exists(name.clone()));
            }
            Err(e) => return Err(io_error(&folder, &e)),
        }
        // The mode asked for is narrowed by the umask; make it exact.
        fs::set_permissions(&folder, Permissions::from_mode(PRIVATE))
            .map_err(|e| io_error(&folder, &e))?;
        Ok(folder)
    }

    /// Every profile's name, sorted.
    pub fn list(&self) -> Result<Vec<ProfileName>, StoreError> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(io_error(&self.dir, &e)),
        };
        let mut names: Vec<ProfileName> = entries
            .flatten()
            .filter_map(|entry| {
                let name = ProfileName::parse(entry.file_name().to_str()?).ok()?;
                is_folder(&entry.path()).then_some(name)
            })
            .collect();
        names.sort();
        Ok(names)
    }

    /// Deletes profile `name` and every file in it, unless it is in use.
    pub fn delete(&self, name: &ProfileName) -> Result<(), StoreError> {
        let folder = self.folder(name);
        // Held until the folder is gone, so no browser starts on it meanwhile.
        let _lock = self.lock(name)?;
        fs::remove_dir_all(&folder).map_err(|e| io_error(&folder, &e))
    }

    /// Takes profile `name`'s lock, without waiting.
    pub fn lock(&self, name: &ProfileName) -> Result<ProfileLock, StoreError> {
        let folder = self.folder(name);
        let missing = || StoreError::Missing(name.clone());
        if !is_folder(&folder) {
            return Err(missing());
        }
        let file = File::open(&folder).map_err(|_| missing())?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(StoreError::InUse(name.clone())),
            Err(TryLockError::Error(e)) => return Err(io_error(&folder, &e)),
        }
        // Deleted, or replaced, between the open and the lock: the lock is on
        // a folder that is no longer the profile.
        let held = file.metadata().map_err(|e| io_error(&folder, &e))?;
        let now = fs::symlink_metadata(&folder).map_err(|_| missing())?;
        if (held.dev(), held.ino()) != (now.dev(), now.ino()) {
            return Err(missing());
        }
        Ok(ProfileLock(file))
    }
}

/// A profile's lock, held until this and every copy of it are dropped.
#[derive(Debug)]
pub struct ProfileLock(File);

impl ProfileLock {
    /// A copy, for a browser to inherit: the lock is held while it is open.
    pub fn share(&self) -> io::Result<OwnedFd> {
        Ok(self.0.try_clone()?.into())
    }
}

/// Whether `path` is a folder itself, not a link to one.
fn is_folder(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

/// Makes `dir` if it is missing, and leaves it open to the user only.
fn private_folder(dir: &Path) -> io::Result<()> {
    match DirBuilder::new().mode(PRIVATE).create(dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    if fs::metadata(dir)?.permissions().mode() & 0o7777 != PRIVATE {
        fs::set_permissions(dir, Permissions::from_mode(PRIVATE))?;
    }
    Ok(())
}

fn io_error(path: &Path, e: &io::Error) -> StoreError {
    StoreError::Io(format!("{}: {e}", path.display()))
}
