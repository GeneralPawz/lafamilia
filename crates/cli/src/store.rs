//! The profile's folder and the file that stands in for a keystore.
//!
//! A terminal has no Keystore. The secrets (the sign-in's refresh token)
//! sit in `secrets.json`, readable by their owner only; whoever can read
//! the file is signed in as that person.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use lafamilia_core::{SecureStore, StoreError};

use crate::error::Fail;

/// The folder of a profile: `$XDG_DATA_HOME/lafamilia/<profile>`, or under
/// `~/.local/share` without it. Nothing is created yet.
pub fn profile_dir(profile: &str) -> Result<PathBuf, Fail> {
    let plain = !profile.is_empty()
        && profile.len() <= 64
        && profile
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !plain {
        return Err(Fail::usage(
            "a profile name is 1 to 64 letters, digits, - or _",
        ));
    }
    let absolute = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let base = absolute("XDG_DATA_HOME")
        .or_else(|| absolute("HOME").map(|home| home.join(".local/share")))
        .ok_or_else(|| Fail::failed("no data folder: set XDG_DATA_HOME or HOME"))?;
    Ok(base.join("lafamilia").join(profile))
}

/// Makes the folder, readable by its owner only.
pub fn make_private_dir(dir: &Path) -> Result<(), String> {
    if let Some(parent) = dir.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("cannot make {}: {e}", parent.display()))?;
    }
    let made = match fs::create_dir(dir) {
        Ok(()) => true,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => false,
        Err(e) => return Err(format!("cannot make {}: {e}", dir.display())),
    };
    #[cfg(unix)]
    if made {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("cannot protect {}: {e}", dir.display()))?;
    }
    let _ = made;
    Ok(())
}

pub struct FileStore {
    path: PathBuf,
    values: Mutex<BTreeMap<String, String>>,
}

impl FileStore {
    /// Opens the store of a profile folder, which exists. A file that
    /// others can read is refused: it may have been read already.
    pub fn open(dir: &Path) -> Result<Self, String> {
        let path = dir.join("secrets.json");
        let values = match fs::read_to_string(&path) {
            Ok(text) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let mode = fs::metadata(&path)
                        .map_err(|e| format!("cannot read {}: {e}", path.display()))?
                        .permissions()
                        .mode();
                    if mode & 0o077 != 0 {
                        return Err(format!(
                            "{} can be read by others; make it private (chmod 600) or delete it and sign in again",
                            path.display()
                        ));
                    }
                }
                serde_json::from_str(&text)
                    .map_err(|_| format!("{} is not a store of secrets", path.display()))?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        };
        Ok(Self {
            path,
            values: Mutex::new(values),
        })
    }

    /// Writes the whole file anew, beside the old one, and swaps them.
    fn save(&self, values: &BTreeMap<String, String>) -> Result<(), String> {
        let temporary = self.path.with_extension("json.new");
        let _ = fs::remove_file(&temporary);
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&temporary)
            .map_err(|e| format!("cannot write {}: {e}", self.path.display()))?;
        let text = serde_json::to_string_pretty(values).map_err(|e| e.to_string())?;
        file.write_all(text.as_bytes())
            .and_then(|()| file.sync_all())
            .map_err(|e| format!("cannot write {}: {e}", self.path.display()))?;
        fs::rename(&temporary, &self.path)
            .map_err(|e| format!("cannot write {}: {e}", self.path.display()))
    }

    fn change(&self, change: impl FnOnce(&mut BTreeMap<String, String>)) -> Result<(), StoreError> {
        let mut values = self.values.lock().expect("the store is not poisoned");
        let mut next = values.clone();
        change(&mut next);
        self.save(&next)
            .map_err(|reason| StoreError::Failed { reason })?;
        *values = next;
        Ok(())
    }
}

impl SecureStore for FileStore {
    fn get(&self, key: String) -> Result<Option<String>, StoreError> {
        Ok(self
            .values
            .lock()
            .expect("the store is not poisoned")
            .get(&key)
            .cloned())
    }

    fn set(&self, key: String, value: String) -> Result<(), StoreError> {
        self.change(|values| {
            values.insert(key, value);
        })
    }

    fn remove(&self, key: String) -> Result<(), StoreError> {
        self.change(|values| {
            values.remove(&key);
        })
    }
}
