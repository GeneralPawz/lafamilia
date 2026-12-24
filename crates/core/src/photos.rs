//! Photos on the phone.
//!
//! A photo is a file named by the SHA-256 of its bytes (see ADR 9). The core
//! keeps the files under the app's photo folder, `<files_dir>/<space>/<hash>`,
//! and a table in the local database that says which of them the server has
//! not got yet. A record mentions a photo by its name; the picture itself
//! travels beside the records:
//!
//! - [`Core::add_photo`] stores the bytes and queues the upload. Nothing is
//!   sent, so it works offline.
//! - [`Core::sync`](crate::Core::sync) uploads a space's queued photos
//!   *before* it sends that space's operations, so that no phone is shown a
//!   record whose photo is not on the server. A photo the server asks about
//!   already is not sent twice; one it refuses for good is given up and
//!   counted in `rejected`. What waits is in the local database and survives
//!   a restart.
//! - [`Core::fetch_photo`] downloads a photo that another phone added, and
//!   checks that the bytes are the photo that its name says.
//!
//! The phone keeps at most [`PHOTO_CACHE_BYTES`] of photos. The least
//! recently shown ones go first; a photo the server has not got is never
//! dropped. Signing out, and leaving a space, delete the photos.

use std::collections::HashMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use lafamilia_api::{MAX_BLOB_BYTES, blob_paths, hex_lower, is_blob_hash, sniff_image};
use lafamilia_sync::Record;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::family::now_millis;
use crate::{Core, CoreError, SyncSummary, refusal};

/// How much the phone keeps of photos it has already sent or fetched.
pub(crate) const PHOTO_CACHE_BYTES: u64 = 500 * 1024 * 1024;

fn invalid(reason: &str) -> CoreError {
    CoreError::Invalid {
        reason: reason.to_owned(),
    }
}

fn storage(error: impl std::fmt::Display) -> CoreError {
    CoreError::Storage {
        reason: error.to_string(),
    }
}

/// A photo as a record field is written: empty (none) or its name.
pub(crate) fn photo_of(text: &str) -> Result<String, CoreError> {
    let text = text.trim();
    if text.is_empty() || is_blob_hash(text) {
        Ok(text.to_owned())
    } else {
        Err(invalid(
            "a photo is named by 64 lowercase hex digits, or empty for none",
        ))
    }
}

/// The photo a record mentions; empty when it has none or the field holds
/// something else.
pub(crate) fn photo_in(record: &Record) -> String {
    record
        .get("photo")
        .and_then(Value::as_str)
        .filter(|hash| is_blob_hash(hash))
        .unwrap_or_default()
        .to_owned()
}

/// The `photo` field to write so that a record mentions `photo`: nothing
/// when it does already (a new record with no photo has no field at all).
pub(crate) fn photo_change(record: Option<&Record>, photo: &str) -> Vec<(&'static str, Value)> {
    let held = record.map(photo_in).unwrap_or_default();
    if held == photo {
        Vec::new()
    } else {
        vec![("photo", json!(photo))]
    }
}

/// A space id is a folder name: nothing that could lead elsewhere.
fn safe_name(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 64
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Writes a file so that it is there whole or not at all.
fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let folder = path.parent().ok_or_else(|| io::Error::other("no folder"))?;
    std::fs::create_dir_all(folder)?;
    let part = folder.join(format!(
        ".{}.part",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("photo")
    ));
    let mut file = std::fs::File::create(&part)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&part, path)
}

/// Answers that say "not this photo, and asking again will not change it".
fn refused_for_good(status: u16) -> bool {
    // 507: the household's room is full. Waiting for room would keep every
    // record of the space from being sent, which is worse than the photo.
    matches!(status, 400 | 403 | 404 | 413 | 415 | 422 | 507)
}

/// Whoever downloads a photo holds this for it; the others wait and find
/// the file.
pub(crate) type Downloads = std::sync::Mutex<HashMap<String, Arc<async_lock::Mutex<()>>>>;

impl Core {
    fn photo_file(&self, space: &str, hash: &str) -> PathBuf {
        Path::new(&self.config.files_dir).join(space).join(hash)
    }

    fn known_space(&self, space: &str) -> Result<(), CoreError> {
        let known = self.households()?.iter().any(|household| {
            household.shared_space == space || household.personal_space.as_deref() == Some(space)
        });
        if known {
            Ok(())
        } else {
            Err(invalid("there is no such space"))
        }
    }

    /// Drops photos that were shown longest ago until at most `limit`
    /// bytes are held. What the server has not got stays.
    pub(crate) fn trim_photos(&self, limit: u64) -> Result<(), CoreError> {
        for (space, hash) in self.local.photos_evict(limit)? {
            let _ = std::fs::remove_file(self.photo_file(&space, &hash));
        }
        Ok(())
    }

    /// Deletes the photos of every space that is not in `keep`.
    pub(crate) fn keep_photos_of(&self, keep: &[String]) -> Result<(), CoreError> {
        self.local.photos_forget_spaces_but(keep)?;
        if let Ok(entries) = std::fs::read_dir(&self.config.files_dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if entry.path().is_dir() && !keep.contains(&name) {
                    // Best effort: the files are a copy, and a failure must
                    // not keep a person from leaving.
                    let _ = std::fs::remove_dir_all(entry.path());
                }
            }
        }
        Ok(())
    }

    /// Uploads the photos of a space that the server has not got, the first
    /// thing a sync does for the space. Without an answer the error ends the
    /// sync: nothing of the space is sent before its photos.
    pub(crate) async fn upload_photos(
        &self,
        space: &str,
        summary: &mut SyncSummary,
    ) -> Result<(), CoreError> {
        let server = self.server()?;
        for hash in self.local.photos_waiting(space)? {
            let bytes = match std::fs::read(self.photo_file(space, &hash)) {
                Ok(bytes) => bytes,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    // The file is gone, and with it the photo.
                    self.local.photo_forget(space, &hash)?;
                    summary.rejected += 1;
                    continue;
                }
                Err(e) => return Err(storage(e)),
            };
            let url = format!(
                "{}{}/{space}{}/{hash}",
                server.url,
                blob_paths::SPACES,
                blob_paths::BLOBS_SUFFIX
            );
            let asked = self.authorized_with("HEAD", &url, "image/*", None).await?;
            match asked.status {
                200 => {
                    self.local.photo_settled(space, &hash)?;
                    continue;
                }
                404 => {}
                status if refused_for_good(status) => {
                    self.local.photo_settled(space, &hash)?;
                    summary.rejected += 1;
                    continue;
                }
                _ => return Err(refusal(&asked)),
            }
            let kind = sniff_image(&bytes).ok_or_else(|| invalid("this is not a photo"))?;
            let sent = self
                .authorized_with("PUT", &url, "application/json", Some((kind, &bytes)))
                .await?;
            match sent.status {
                200 | 201 => self.local.photo_settled(space, &hash)?,
                status if refused_for_good(status) => {
                    self.local.photo_settled(space, &hash)?;
                    summary.rejected += 1;
                }
                _ => return Err(refusal(&sent)),
            }
        }
        Ok(())
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Core {
    /// Keeps a picture as a photo of a space and returns its name, to put
    /// in a record's `photo` field. The bytes must be a JPEG, PNG or WebP
    /// of at most 8 MB; the app scales a picture down first. The upload
    /// waits for the next sync.
    pub fn add_photo(&self, space: String, bytes: Vec<u8>) -> Result<String, CoreError> {
        self.known_space(&space)?;
        if bytes.len() > MAX_BLOB_BYTES {
            return Err(invalid("a photo weighs at most 8 MB: scale it down first"));
        }
        if sniff_image(&bytes).is_none() {
            return Err(invalid("a photo is a JPEG, PNG or WebP picture"));
        }
        let hash = hex_lower(Sha256::digest(&bytes).as_ref());
        let path = self.photo_file(&space, &hash);
        if !path.is_file() {
            write_whole(&path, &bytes).map_err(storage)?;
        }
        // Waiting again even if it was sent before: the server drops a photo
        // that no record mentioned for 30 days, and asking is cheap.
        self.local
            .photo_note(&space, &hash, bytes.len() as u64, now_millis(), true)?;
        self.trim_photos(PHOTO_CACHE_BYTES)?;
        Ok(hash)
    }

    /// Where the photo is on this phone, if it is here.
    pub fn photo_path(&self, space: String, hash: String) -> Option<String> {
        if !safe_name(&space) || !is_blob_hash(&hash) {
            return None;
        }
        let path = self.photo_file(&space, &hash);
        let meta = std::fs::metadata(&path)
            .ok()
            .filter(std::fs::Metadata::is_file)?;
        // Shown now: the last to be dropped.
        let _ = self
            .local
            .photo_note(&space, &hash, meta.len(), now_millis(), false);
        path.to_str().map(str::to_owned)
    }

    /// Where the photo is on this phone, downloading it first if it is not
    /// here. The bytes must be the photo that the name says. However many
    /// callers ask for one photo at once, it is downloaded once.
    pub async fn fetch_photo(&self, space: String, hash: String) -> Result<String, CoreError> {
        if !safe_name(&space) || !is_blob_hash(&hash) {
            return Err(invalid("a photo is named by 64 lowercase hex digits"));
        }
        if let Some(path) = self.photo_path(space.clone(), hash.clone()) {
            return Ok(path);
        }
        self.known_space(&space)?;
        let lock = {
            let mut downloads = self
                .downloads
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            downloads
                .entry(format!("{space}/{hash}"))
                .or_default()
                .clone()
        };
        let held = lock.lock().await;
        let result = self.download_photo(&space, &hash).await;
        drop(held);
        let mut downloads = self
            .downloads
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // Nobody else waits for it: this entry is no longer needed.
        if Arc::strong_count(&lock) == 2 {
            downloads.remove(&format!("{space}/{hash}"));
        }
        result
    }
}

impl Core {
    async fn download_photo(&self, space: &str, hash: &str) -> Result<String, CoreError> {
        // Somebody may have finished it while this call waited.
        if let Some(path) = self.photo_path(space.to_owned(), hash.to_owned()) {
            return Ok(path);
        }
        let url = format!(
            "{}{}/{space}{}/{hash}",
            self.server()?.url,
            blob_paths::SPACES,
            blob_paths::BLOBS_SUFFIX
        );
        let response = self.authorized_with("GET", &url, "image/*", None).await?;
        if response.status != 200 {
            return Err(refusal(&response));
        }
        let bytes = response.body;
        if bytes.len() > MAX_BLOB_BYTES
            || sniff_image(&bytes).is_none()
            || hex_lower(Sha256::digest(&bytes).as_ref()) != hash
        {
            return Err(invalid(
                "the server's answer is not the photo that its name says",
            ));
        }
        let path = self.photo_file(space, hash);
        write_whole(&path, &bytes).map_err(storage)?;
        self.local
            .photo_note(space, hash, bytes.len() as u64, now_millis(), false)?;
        self.trim_photos(PHOTO_CACHE_BYTES)?;
        path.to_str()
            .map(str::to_owned)
            .ok_or_else(|| storage("the photo folder is not text"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CoreConfig, PlainHttp, SecureStore, StoreError, Transport};

    struct Nowhere;

    #[async_trait::async_trait]
    impl Transport for Nowhere {
        async fn send(
            &self,
            _: crate::HttpRequest,
        ) -> Result<crate::HttpResponse, crate::TransportError> {
            Err(crate::TransportError::Failed {
                reason: "no network".to_owned(),
            })
        }
    }

    struct NoSecrets;

    impl SecureStore for NoSecrets {
        fn get(&self, _: String) -> Result<Option<String>, StoreError> {
            Ok(None)
        }
        fn set(&self, _: String, _: String) -> Result<(), StoreError> {
            Ok(())
        }
        fn remove(&self, _: String) -> Result<(), StoreError> {
            Ok(())
        }
    }

    fn core(dir: &Path) -> Arc<Core> {
        Core::open(
            CoreConfig {
                db_path: dir.join("app.db").to_str().unwrap().to_owned(),
                client_id: "test".to_owned(),
                redirect_uri: "test:/oauth".to_owned(),
                files_dir: dir.join("photos").to_str().unwrap().to_owned(),
                app_version: "test".to_owned(),
                plain_http: PlainHttp::Never,
            },
            Arc::new(Nowhere),
            Arc::new(NoSecrets),
        )
        .unwrap()
    }

    /// A photo of 100 bytes that was last shown at `used`.
    fn held(core: &Core, seed: char, used: u64, pending: bool) -> String {
        let hash = seed.to_string().repeat(64);
        write_whole(&core.photo_file("home", &hash), &[0xff; 100]).unwrap();
        core.local
            .photo_note("home", &hash, 100, used, pending)
            .unwrap();
        hash
    }

    fn here(core: &Core, hash: &str) -> bool {
        core.photo_file("home", hash).is_file()
    }

    #[test]
    fn the_least_recently_shown_photos_go_first_and_waiting_ones_stay() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        let waiting = held(&core, 'a', 1, true);
        let old = held(&core, 'b', 2, false);
        let middle = held(&core, 'c', 3, false);
        let new = held(&core, 'd', 4, false);

        // Within the limit nothing goes.
        core.trim_photos(400).unwrap();
        assert!(
            [&waiting, &old, &middle, &new]
                .iter()
                .all(|h| here(&core, h))
        );

        // 150 bytes too many: the two that were shown longest ago.
        core.trim_photos(250).unwrap();
        assert!(here(&core, &waiting) && here(&core, &new));
        assert!(!here(&core, &old) && !here(&core, &middle));

        // Even with no room at all, what the server has not got stays.
        core.trim_photos(0).unwrap();
        assert!(here(&core, &waiting));
        assert!(!here(&core, &new));
    }

    #[test]
    fn showing_a_photo_makes_it_the_last_to_go() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        let old = held(&core, 'b', 1, false);
        let newer = held(&core, 'c', 2, false);
        // Shown now, which is later than anything above.
        assert!(core.photo_path("home".to_owned(), old.clone()).is_some());
        core.trim_photos(100).unwrap();
        assert!(here(&core, &old));
        assert!(!here(&core, &newer));
    }

    #[test]
    fn a_cache_limit_of_500_megabytes_is_the_setting() {
        assert_eq!(PHOTO_CACHE_BYTES, 500 * 1024 * 1024);
    }

    #[test]
    fn a_photo_field_is_empty_or_a_name() {
        assert_eq!(photo_of("").unwrap(), "");
        assert_eq!(photo_of(&"a".repeat(64)).unwrap(), "a".repeat(64));
        for bad in ["a", "A".repeat(64).as_str(), "../x"] {
            assert!(photo_of(bad).is_err(), "{bad}");
        }
    }
}
