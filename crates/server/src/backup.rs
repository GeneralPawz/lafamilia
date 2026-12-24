//! Backup and restore of the data folder.
//!
//! A backup is one `.tar.zst` file: the database as a consistent copy taken
//! while the server runs, the server's key, everything under `blobs/`, and
//! last of all `manifest.json`, which says what the archive holds (the
//! format, the server's version, the schema version, the time, and every
//! file with its size and SHA-256). The manifest comes last so that a backup
//! can be written in one pass to a pipe.
//!
//! A backup is not encrypted. Whoever has it can read everything the family
//! stored except what the apps sealed for themselves (the health vaults),
//! and the key that seals the identity providers' secrets is in it. Encrypt
//! it before it leaves the machine (`age`, `restic`).
//!
//! A restore unpacks into a staging folder inside the data folder, checks
//! the manifest and every hash, refuses a newer schema, and only then moves
//! the old data aside and the new data into place. It never trusts a name in
//! the archive: only regular files with the names a backup holds are
//! unpacked, and their paths are never joined from anything but plain
//! components.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::db;
use crate::lock::{DataLock, LOCK_FILE, LockError};
use crate::secrets::{KeyError, ServerKey};

pub const FORMAT: &str = "lafamilia-backup/1";
pub const MANIFEST: &str = "manifest.json";
pub const DB_FILE: &str = "lafamilia.db";
pub const KEY_FILE: &str = "keys/server.key";
pub const BLOBS_DIR: &str = "blobs";
/// The suffix of the files `backup` makes in a directory.
pub const SUFFIX: &str = ".tar.zst";
const NAME_PREFIX: &str = "lafamilia-";
/// What the old data is moved into by a restore, with the time appended.
const ASIDE_PREFIX: &str = "before-restore-";
const ZSTD_MAGIC: [u8; 4] = [0x28, 0xb5, 0x2f, 0xfd];
const MANIFEST_LIMIT: u64 = 64 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    #[error(transparent)]
    Db(#[from] db::DbError),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Key(#[from] KeyError),
    #[error(transparent)]
    Lock(#[from] LockError),
    #[error("{what}: {source}")]
    Io {
        what: String,
        #[source]
        source: io::Error,
    },
    #[error("{0} exists already: a backup never overwrites a file")]
    Exists(String),
    #[error("{0}")]
    Refused(String),
    #[error("this is not a usable backup: {0}")]
    Invalid(String),
}

fn io_at(what: impl Into<String>) -> impl FnOnce(io::Error) -> BackupError {
    let what = what.into();
    move |source| BackupError::Io { what, source }
}

/// What a backup says about itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: String,
    pub server_version: String,
    pub schema_version: i64,
    /// Seconds since 1970.
    pub created_at: i64,
    pub files: Vec<FileEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A reader that hashes and counts what passes through it.
struct Hashing<R> {
    inner: R,
    hasher: Sha256,
    size: u64,
}

impl<R: Read> Hashing<R> {
    fn new(inner: R) -> Self {
        Self {
            inner,
            hasher: Sha256::new(),
            size: 0,
        }
    }

    fn finish(self) -> (u64, String) {
        (self.size, hex(&self.hasher.finalize()))
    }
}

impl<R: Read> Read for Hashing<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.hasher.update(&buf[..n]);
        self.size += n as u64;
        Ok(n)
    }
}

/// `YYYYMMDDTHHMMSSZ` for a time in seconds since 1970 (UTC).
pub fn stamp(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let rest = seconds.rem_euclid(86_400);
    // Days since 1970 to a civil date (H. Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// The name a backup gets in a directory.
pub fn file_name(seconds: i64) -> String {
    format!("{NAME_PREFIX}{}{SUFFIX}", stamp(seconds))
}

/// Whether a name is one that `backup` gives its files in a directory.
fn is_backup_name(name: &str) -> bool {
    let Some(stamp) = name
        .strip_prefix(NAME_PREFIX)
        .and_then(|rest| rest.strip_suffix(SUFFIX))
    else {
        return false;
    };
    let b = stamp.as_bytes();
    b.len() == 16
        && b[8] == b'T'
        && b[15] == b'Z'
        && b[..8].iter().chain(&b[9..15]).all(u8::is_ascii_digit)
}

// --- backup -----------------------------------------------------------------

/// Where a backup goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A file, whose name ends in `.tar.zst`.
    File(PathBuf),
    /// An existing directory, where the backup is named by its time.
    Directory(PathBuf),
}

impl Target {
    /// Reads what a person typed: an existing directory, or a new file whose
    /// name ends in `.tar.zst`. Anything else is refused rather than guessed.
    pub fn parse(text: &str) -> Result<Self, BackupError> {
        let path = PathBuf::from(text);
        if path.is_dir() {
            Ok(Self::Directory(path))
        } else if text.ends_with(SUFFIX) {
            Ok(Self::File(path))
        } else {
            Err(BackupError::Refused(format!(
                "{text} is neither an existing directory nor a file name ending in {SUFFIX}"
            )))
        }
    }
}

/// What a backup made.
#[derive(Debug, Clone, Serialize)]
pub struct Made {
    /// The file written; none when the backup went to a pipe.
    pub path: Option<PathBuf>,
    /// The size of the archive in bytes.
    pub bytes: u64,
    pub manifest: Manifest,
    /// Older backups of this command that `--keep` deleted.
    pub removed: Vec<PathBuf>,
}

/// Makes a backup into a file or a directory, and with `keep` deletes the
/// oldest backups of the directory that this command made, beyond that many.
pub fn backup(
    data_dir: &Path,
    target: &Target,
    keep: Option<usize>,
    now: i64,
) -> Result<Made, BackupError> {
    if keep == Some(0) {
        return Err(BackupError::Refused(
            "--keep 0 would delete the backup just made".to_owned(),
        ));
    }
    let (dir, path) = match target {
        Target::File(path) => {
            if keep.is_some() {
                return Err(BackupError::Refused(
                    "--keep needs a directory: it names the backups by their time".to_owned(),
                ));
            }
            let dir = match path.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => parent.to_owned(),
                _ => PathBuf::from("."),
            };
            (dir, path.clone())
        }
        Target::Directory(dir) => (dir.clone(), dir.join(file_name(now))),
    };
    if path.exists() {
        return Err(BackupError::Exists(path.display().to_string()));
    }
    // The file gets its name only when it is complete, and never replaces one.
    let mut temp = tempfile::Builder::new()
        .prefix(".lafamilia-backup-")
        .suffix(".tmp")
        .tempfile_in(&dir)
        .map_err(io_at(format!("cannot write in {}", dir.display())))?;
    let manifest = write(data_dir, io::BufWriter::new(temp.as_file_mut()), now)?;
    temp.as_file()
        .sync_all()
        .map_err(io_at(format!("cannot write {}", path.display())))?;
    let bytes = temp
        .as_file()
        .metadata()
        .map_err(io_at(format!("cannot read {}", path.display())))?
        .len();
    temp.persist_noclobber(&path).map_err(|e| {
        if e.error.kind() == io::ErrorKind::AlreadyExists {
            BackupError::Exists(path.display().to_string())
        } else {
            io_at(format!("cannot write {}", path.display()))(e.error)
        }
    })?;
    let removed = match (target, keep) {
        (Target::Directory(dir), Some(keep)) => prune(dir, keep, &path)?,
        _ => Vec::new(),
    };
    Ok(Made {
        path: Some(path),
        bytes,
        manifest,
        removed,
    })
}

/// Deletes the backups of a directory beyond the `keep` newest. It touches
/// only files named as `backup` names them, that start like a zstd frame,
/// and never `just_made`.
fn prune(dir: &Path, keep: usize, just_made: &Path) -> Result<Vec<PathBuf>, BackupError> {
    let here = |e| io_at(format!("cannot read {}", dir.display()))(e);
    let mut ours = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(here)? {
        let entry = entry.map_err(here)?;
        let path = entry.path();
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let is_file = entry.file_type().map_err(here)?.is_file();
        if is_file && is_backup_name(&name) && starts_like_zstd(&path) {
            ours.push((name, path));
        }
    }
    // The names hold the time, so the newest sort last.
    ours.sort();
    let mut removed = Vec::new();
    let excess = ours.len().saturating_sub(keep);
    for (_, path) in ours.into_iter().take(excess) {
        if path == just_made {
            continue;
        }
        std::fs::remove_file(&path).map_err(io_at(format!("cannot delete {}", path.display())))?;
        removed.push(path);
    }
    Ok(removed)
}

fn starts_like_zstd(path: &Path) -> bool {
    let mut head = [0u8; 4];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut head))
        .is_ok()
        && head == ZSTD_MAGIC
}

/// Writes a backup of the data folder to `out`, in one pass.
pub fn write<W: Write>(data_dir: &Path, out: W, now: i64) -> Result<Manifest, BackupError> {
    // Both are needed to read the database again; a backup without the key
    // would silently lose the providers' secrets.
    ServerKey::load(data_dir)?;
    let scratch = tempfile::Builder::new()
        .prefix(".lafamilia-snapshot-")
        .tempdir_in(data_dir)
        .map_err(io_at(format!("cannot write in {}", data_dir.display())))?;
    let snapshot = scratch.path().join(DB_FILE);
    let schema_version = take_snapshot(&data_dir.join(DB_FILE), &snapshot)?;

    let encoder = zstd::stream::write::Encoder::new(out, 3).map_err(io_at("cannot compress"))?;
    let mut builder = tar::Builder::new(encoder);
    let mut files = vec![
        append_file(&mut builder, DB_FILE, &snapshot, now)?
            .expect("the snapshot was just made and is not touched"),
        append_file(&mut builder, KEY_FILE, &data_dir.join(KEY_FILE), now)?
            .ok_or_else(|| BackupError::Refused("the server's key file vanished".to_owned()))?,
    ];
    let blobs = data_dir.join(BLOBS_DIR);
    if blobs.is_dir() {
        let mut names = Vec::new();
        list_files(&blobs, BLOBS_DIR, &mut names)?;
        for (name, path) in names {
            // A file that went away since the listing is no part of the backup.
            files.extend(append_file(&mut builder, &name, &path, now)?);
        }
    }
    let manifest = Manifest {
        format: FORMAT.to_owned(),
        server_version: env!("CARGO_PKG_VERSION").to_owned(),
        schema_version,
        created_at: now,
        files,
    };
    let text = serde_json::to_vec_pretty(&manifest).expect("a manifest is serialisable");
    append_bytes(&mut builder, MANIFEST, &text, now)?;
    let encoder = builder
        .into_inner()
        .map_err(io_at("cannot finish the archive"))?;
    let mut out = encoder
        .finish()
        .map_err(io_at("cannot finish the archive"))?;
    out.flush().map_err(io_at("cannot finish the archive"))?;
    Ok(manifest)
}

/// A consistent copy of the database, taken while others read and write, and
/// the schema version it is at.
fn take_snapshot(from: &Path, to: &Path) -> Result<i64, BackupError> {
    let conn = db::open_existing(from)?;
    let target = to
        .to_str()
        .ok_or_else(|| BackupError::Refused("the path of the snapshot is not text".to_owned()))?;
    conn.execute("VACUUM INTO ?1", [target])?;
    drop(conn);
    // What was copied is what is checked: a damaged database is not backed up
    // as if it were fine.
    let copy = Connection::open_with_flags(to, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let verdict: String = copy.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    if verdict != "ok" {
        return Err(BackupError::Refused(format!(
            "the database is damaged ({verdict}): nothing was backed up. `check` says more"
        )));
    }
    Ok(db::user_version(&copy)?)
}

/// The files under `dir`, in order, with their names in the archive.
fn list_files(
    dir: &Path,
    name: &str,
    into: &mut Vec<(String, PathBuf)>,
) -> Result<(), BackupError> {
    let here = |e| io_at(format!("cannot read {}", dir.display()))(e);
    let mut entries = std::fs::read_dir(dir)
        .map_err(here)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(here)?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let path = entry.path();
        let file_name = entry.file_name();
        let Some(part) = file_name.to_str() else {
            return Err(BackupError::Refused(format!(
                "{} has a name that is not text",
                path.display()
            )));
        };
        if part.starts_with('.') {
            // Uploads that are not finished yet.
            continue;
        }
        let name = format!("{name}/{part}");
        let kind = entry.file_type().map_err(here)?;
        if kind.is_dir() {
            list_files(&path, &name, into)?;
        } else if kind.is_file() {
            into.push((name, path));
        } else {
            return Err(BackupError::Refused(format!(
                "{} is neither a file nor a folder: a backup holds nothing else",
                path.display()
            )));
        }
    }
    Ok(())
}

fn header(size: u64, now: i64) -> tar::Header {
    let mut header = tar::Header::new_gnu();
    header.set_size(size);
    header.set_mode(0o600);
    header.set_mtime(now.max(0) as u64);
    header.set_entry_type(tar::EntryType::Regular);
    header
}

/// Adds a file; `None` if it is not there any more.
fn append_file<W: Write>(
    builder: &mut tar::Builder<W>,
    name: &str,
    path: &Path,
    now: i64,
) -> Result<Option<FileEntry>, BackupError> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_at(format!("cannot read {}", path.display()))(e)),
    };
    let size = file
        .metadata()
        .map_err(io_at(format!("cannot read {}", path.display())))?
        .len();
    let mut reader = Hashing::new(file.take(size));
    builder
        .append_data(&mut header(size, now), name, &mut reader)
        .map_err(io_at(format!("cannot add {name} to the backup")))?;
    let (size, sha256) = reader.finish();
    Ok(Some(FileEntry {
        path: name.to_owned(),
        size,
        sha256,
    }))
}

fn append_bytes<W: Write>(
    builder: &mut tar::Builder<W>,
    name: &str,
    bytes: &[u8],
    now: i64,
) -> Result<(), BackupError> {
    builder
        .append_data(&mut header(bytes.len() as u64, now), name, bytes)
        .map_err(io_at(format!("cannot add {name} to the backup")))
}

// --- restore ----------------------------------------------------------------

/// What a restore did.
#[derive(Debug, Clone, Serialize)]
pub struct Restored {
    pub manifest: Manifest,
    /// Where the data that was there before went; none if the folder was empty.
    pub moved_aside: Option<PathBuf>,
    /// Whether every sign-in and unused invitation was ended on the way.
    pub sign_ins_ended: bool,
}

/// Puts the backup read from `input` into the data folder, and ends every
/// sign-in in it: see [`restore_with`].
///
/// Nothing in the folder changes until the whole archive has been read and
/// every file in it matches the manifest.
pub fn restore<R: Read>(
    data_dir: &Path,
    input: R,
    force: bool,
    now: i64,
) -> Result<Restored, BackupError> {
    restore_with(data_dir, input, force, now, false)
}

/// Like [`restore`]. A backup holds the sign-ins that were open when it was
/// made, and one that was ended since (a lost phone, a person who left)
/// would work again, so they are ended: grants, codes, waiting sign-ins and
/// consents, with the push targets that go with the grants, and invitations
/// that nobody used. Everybody signs in again. `keep_sign_ins` is for moving
/// a server to another machine, where nothing was ended in between.
pub fn restore_with<R: Read>(
    data_dir: &Path,
    input: R,
    force: bool,
    now: i64,
    keep_sign_ins: bool,
) -> Result<Restored, BackupError> {
    let _lock = DataLock::acquire(data_dir)?;
    let old = existing_data(data_dir)?;
    if !old.is_empty() && !force {
        return Err(BackupError::Refused(format!(
            "the data folder {} is not empty: restore into an empty folder, or add --force to move what is there aside first",
            data_dir.display()
        )));
    }
    let staging = tempfile::Builder::new()
        .prefix(".restore-")
        .tempdir_in(data_dir)
        .map_err(io_at(format!("cannot write in {}", data_dir.display())))?;
    let manifest = unpack(input, staging.path())?;
    check_staged(&manifest, staging.path())?;
    if !keep_sign_ins {
        end_sign_ins(&staging.path().join(DB_FILE))?;
    }

    let aside = if old.is_empty() {
        None
    } else {
        let aside = data_dir.join(format!("{ASIDE_PREFIX}{}", stamp(now)));
        std::fs::create_dir(&aside).map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists {
                BackupError::Refused(format!(
                    "{} exists already: wait a second or move it away",
                    aside.display()
                ))
            } else {
                io_at(format!("cannot make {}", aside.display()))(e)
            }
        })?;
        for name in &old {
            std::fs::rename(data_dir.join(name), aside.join(name)).map_err(io_at(format!(
                "cannot move {} aside (what moved is in {})",
                name.to_string_lossy(),
                aside.display()
            )))?;
        }
        Some(aside)
    };
    for entry in
        std::fs::read_dir(staging.path()).map_err(io_at("cannot read the unpacked backup"))?
    {
        let entry = entry.map_err(io_at("cannot read the unpacked backup"))?;
        if entry.file_name() == MANIFEST {
            continue;
        }
        std::fs::rename(entry.path(), data_dir.join(entry.file_name())).map_err(io_at(format!(
            "cannot move {} into place (the old data is in {})",
            entry.file_name().to_string_lossy(),
            aside.as_deref().map_or_else(
                || "no place: there was none".to_owned(),
                |a| a.display().to_string()
            )
        )))?;
    }
    // What devices sent since this backup is gone from it: they are told by
    // a new name of the data, and send their own edits again.
    crate::store::renew_generation(&db::open_existing(&data_dir.join(DB_FILE))?)?;
    Ok(Restored {
        manifest,
        moved_aside: aside,
        sign_ins_ended: !keep_sign_ins,
    })
}

/// Ends every sign-in and unused invitation in an unpacked database. The
/// push targets go with their grants.
fn end_sign_ins(database: &Path) -> Result<(), BackupError> {
    let conn = Connection::open_with_flags(
        database,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.execute_batch(
        "BEGIN;
         DELETE FROM grants;
         DELETE FROM auth_codes;
         DELETE FROM pending_logins;
         DELETE FROM pending_consents;
         DELETE FROM invitations WHERE used_by IS NULL;
         COMMIT;",
    )?;
    Ok(())
}

/// What is in the data folder that a restore would replace: everything
/// except the lock file, the folders of earlier restores and the scratch of
/// the commands themselves.
fn existing_data(data_dir: &Path) -> Result<Vec<std::ffi::OsString>, BackupError> {
    let here = io_at(format!("cannot read {}", data_dir.display()));
    let mut names = Vec::new();
    for entry in std::fs::read_dir(data_dir).map_err(here)? {
        let name = entry
            .map_err(io_at(format!("cannot read {}", data_dir.display())))?
            .file_name();
        let text = name.to_string_lossy();
        if text == LOCK_FILE || text.starts_with(ASIDE_PREFIX) {
            continue;
        }
        names.push(name);
    }
    names.sort();
    Ok(names)
}

/// The name of an entry as a path of plain components, or why not.
fn archive_name(path: &Path) -> Result<String, BackupError> {
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => parts.push(
                part.to_str()
                    .ok_or_else(|| BackupError::Invalid("a name is not text".to_owned()))?,
            ),
            _ => {
                return Err(BackupError::Invalid(format!(
                    "the name {} leaves the data folder",
                    path.display()
                )));
            }
        }
    }
    if parts.is_empty() {
        return Err(BackupError::Invalid("an entry has no name".to_owned()));
    }
    Ok(parts.join("/"))
}

fn belongs_in_a_backup(name: &str) -> bool {
    name == DB_FILE
        || name == KEY_FILE
        || name
            .strip_prefix(BLOBS_DIR)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Unpacks into `staging` and returns the manifest, once every file matches it.
fn unpack<R: Read>(input: R, staging: &Path) -> Result<Manifest, BackupError> {
    let decoder = zstd::stream::read::Decoder::new(input)
        .map_err(|e| BackupError::Invalid(format!("it is not zstd data ({e})")))?;
    let mut archive = tar::Archive::new(decoder);
    let broken = |e: io::Error| BackupError::Invalid(format!("it cannot be read ({e})"));
    let mut seen: BTreeMap<String, (u64, String)> = BTreeMap::new();
    let mut manifest_text: Option<Vec<u8>> = None;
    for entry in archive.entries().map_err(broken)? {
        let mut entry = entry.map_err(broken)?;
        if !entry.header().entry_type().is_file() {
            return Err(BackupError::Invalid(
                "it holds something that is not a plain file".to_owned(),
            ));
        }
        let name = archive_name(&entry.path().map_err(broken)?)?;
        if name == MANIFEST {
            if manifest_text.is_some() {
                return Err(BackupError::Invalid("it has two manifests".to_owned()));
            }
            let mut text = Vec::new();
            (&mut entry)
                .take(MANIFEST_LIMIT + 1)
                .read_to_end(&mut text)
                .map_err(broken)?;
            if text.len() as u64 > MANIFEST_LIMIT {
                return Err(BackupError::Invalid("its manifest is too large".to_owned()));
            }
            manifest_text = Some(text);
        } else if belongs_in_a_backup(&name) {
            let path = name
                .split('/')
                .fold(staging.to_owned(), |p, part| p.join(part));
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(io_at("cannot unpack"))?;
            }
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&path).map_err(|e| {
                if e.kind() == io::ErrorKind::AlreadyExists {
                    BackupError::Invalid(format!("it holds {name} twice"))
                } else {
                    io_at("cannot unpack")(e)
                }
            })?;
            let mut reader = Hashing::new(&mut entry);
            io::copy(&mut reader, &mut file).map_err(broken)?;
            file.sync_all().map_err(io_at("cannot unpack"))?;
            seen.insert(name, reader.finish());
        } else {
            return Err(BackupError::Invalid(format!(
                "it holds {name}, which no backup has"
            )));
        }
    }
    let text = manifest_text.ok_or_else(|| {
        BackupError::Invalid("it has no manifest: it is cut short or not a backup".to_owned())
    })?;
    let manifest: Manifest = serde_json::from_slice(&text)
        .map_err(|e| BackupError::Invalid(format!("its manifest cannot be read ({e})")))?;
    if manifest.format != FORMAT {
        return Err(BackupError::Invalid(format!(
            "its format is {}, this server reads {FORMAT}",
            manifest.format
        )));
    }
    let listed: BTreeSet<&str> = manifest.files.iter().map(|f| f.path.as_str()).collect();
    if listed.len() != manifest.files.len() {
        return Err(BackupError::Invalid(
            "its manifest lists a file twice".to_owned(),
        ));
    }
    for file in &manifest.files {
        match seen.get(&file.path) {
            None => {
                return Err(BackupError::Invalid(format!(
                    "{} is in the manifest but not in the archive",
                    file.path
                )));
            }
            Some((size, sha256)) if *size != file.size || *sha256 != file.sha256 => {
                return Err(BackupError::Invalid(format!(
                    "{} does not match its hash: the file was changed or damaged",
                    file.path
                )));
            }
            Some(_) => {}
        }
    }
    if let Some(extra) = seen.keys().find(|name| !listed.contains(name.as_str())) {
        return Err(BackupError::Invalid(format!(
            "{extra} is in the archive but not in the manifest"
        )));
    }
    for needed in [DB_FILE, KEY_FILE] {
        if !listed.contains(needed) {
            return Err(BackupError::Invalid(format!("it has no {needed}")));
        }
    }
    Ok(manifest)
}

/// What the unpacked data must be before it replaces anything: a database
/// this server can read, and a key.
fn check_staged(manifest: &Manifest, staging: &Path) -> Result<(), BackupError> {
    let known = db::schema_version();
    if manifest.schema_version > known {
        return Err(BackupError::Refused(format!(
            "the backup has schema version {}, this server knows {known}: it was made by a newer server. Restore it with that server's version",
            manifest.schema_version
        )));
    }
    let conn =
        Connection::open_with_flags(staging.join(DB_FILE), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let version = db::user_version(&conn)?;
    if version != manifest.schema_version {
        return Err(BackupError::Invalid(format!(
            "the manifest says schema version {}, the database is at {version}",
            manifest.schema_version
        )));
    }
    let verdict: String = conn.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    if verdict != "ok" {
        return Err(BackupError::Invalid(format!(
            "its database is damaged ({verdict})"
        )));
    }
    ServerKey::load(staging)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    /// A data folder as a server that ran leaves it: a database with a
    /// stored provider, the key, and some blobs.
    fn data_folder(provider_secret: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join(DB_FILE)).unwrap();
        let key = ServerKey::load_or_create(dir.path()).unwrap();
        let sealed = key.seal(&crate::provider_context("keycloak"), provider_secret);
        let conn = db::open_existing(&dir.path().join(DB_FILE)).unwrap();
        conn.execute(
            "INSERT INTO providers (id, name, issuer, client_id, client_secret, scopes, created_at)
             VALUES ('keycloak', 'Keycloak', 'https://id.example.org', 'lafamilia', ?1, 'openid', 1)",
            [sealed],
        )
        .unwrap();
        drop((db, conn));
        let blob = dir.path().join("blobs/space-1/ab");
        std::fs::create_dir_all(&blob).unwrap();
        std::fs::write(blob.join("abcdef"), b"blob-content-ONE").unwrap();
        std::fs::write(dir.path().join("blobs/space-1/top"), b"blob-content-TWO").unwrap();
        dir
    }

    fn archive_of(data: &Path) -> Vec<u8> {
        let mut out = Vec::new();
        write(data, &mut out, 1_700_000_000).unwrap();
        out
    }

    #[test]
    fn times_are_written_in_utc() {
        assert_eq!(stamp(0), "19700101T000000Z");
        assert_eq!(stamp(1_700_000_000), "20231114T221320Z");
        assert_eq!(stamp(951_782_399), "20000228T235959Z");
        assert_eq!(stamp(951_782_400), "20000229T000000Z");
    }

    #[test]
    fn only_names_that_backup_makes_are_recognised() {
        assert!(is_backup_name("lafamilia-20231114T221320Z.tar.zst"));
        assert!(!is_backup_name("lafamilia-20231114T221320Z.tar.zst.old"));
        assert!(!is_backup_name("lafamilia-2023.tar.zst"));
        assert!(!is_backup_name("my-lafamilia-20231114T221320Z.tar.zst"));
        assert!(!is_backup_name("lafamilia-2023111aT221320Z.tar.zst"));
    }

    #[test]
    fn an_upload_that_is_not_finished_is_no_part_of_a_backup() {
        let source = data_folder("hunter2");
        let tmp = source.path().join("blobs/.tmp");
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(tmp.join("half"), b"hal").unwrap();
        let target = tempfile::tempdir().unwrap();
        let archive = archive_of(source.path());
        restore(target.path(), &archive[..], false, 1_700_000_100).unwrap();
        assert!(target.path().join("blobs/space-1/top").exists());
        assert!(!target.path().join("blobs/.tmp").exists());
    }

    #[test]
    fn a_restore_gives_the_data_another_generation() {
        let source = data_folder("hunter2");
        let before =
            crate::store::generation(&db::open_existing(&source.path().join(DB_FILE)).unwrap())
                .unwrap();
        let archive = archive_of(source.path());
        let target = tempfile::tempdir().unwrap();
        restore(target.path(), &archive[..], false, 1_700_000_100).unwrap();
        let after =
            crate::store::generation(&db::open_existing(&target.path().join(DB_FILE)).unwrap())
                .unwrap();
        assert_eq!(after.len(), 32);
        assert_ne!(after, before);
    }

    #[test]
    fn a_restore_round_trip_brings_back_data_blobs_and_a_sealed_secret() {
        let source = data_folder("hunter2");
        let archive = archive_of(source.path());

        let target = tempfile::tempdir().unwrap();
        let restored = restore(target.path(), &archive[..], false, 1_700_000_100).unwrap();
        assert!(restored.moved_aside.is_none());
        assert_eq!(restored.manifest.schema_version, db::schema_version());

        // The restored folder opens like any server's.
        let db = Db::open(&target.path().join(DB_FILE)).unwrap();
        let key = ServerKey::load(target.path()).unwrap();
        let sealed: Vec<u8> = db::open_existing(&target.path().join(DB_FILE))
            .unwrap()
            .query_row("SELECT client_secret FROM providers", [], |r| r.get(0))
            .unwrap();
        drop(db);
        assert_eq!(
            key.open(&crate::provider_context("keycloak"), &sealed)
                .unwrap(),
            "hunter2"
        );
        assert_eq!(
            std::fs::read(target.path().join("blobs/space-1/ab/abcdef")).unwrap(),
            b"blob-content-ONE"
        );
        assert_eq!(
            std::fs::read(target.path().join("blobs/space-1/top")).unwrap(),
            b"blob-content-TWO"
        );
        // No scratch is left behind.
        let names: Vec<_> = std::fs::read_dir(target.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert!(names.iter().all(|n| !n.starts_with('.')), "{names:?}");
    }

    #[test]
    fn a_backup_of_a_busy_database_is_whole_and_consistent() {
        let data = data_folder("s");
        let path = data.path().join(DB_FILE);
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let writer = {
            let (path, stop) = (path.clone(), stop.clone());
            std::thread::spawn(move || {
                let conn = db::open_existing(&path).unwrap();
                let mut n = 0;
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    // Two rows that belong together, in one transaction.
                    let tx = conn.unchecked_transaction().unwrap();
                    tx.execute(
                        "INSERT INTO meta (key, value) VALUES (?1, 'x')",
                        [format!("a{n}")],
                    )
                    .unwrap();
                    tx.execute(
                        "INSERT INTO meta (key, value) VALUES (?1, 'x')",
                        [format!("b{n}")],
                    )
                    .unwrap();
                    tx.commit().unwrap();
                    n += 1;
                }
                n
            })
        };
        let mut archives = Vec::new();
        for _ in 0..5 {
            archives.push(archive_of(data.path()));
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let written = writer.join().unwrap();
        assert!(written > 0, "the writer ran while the backups were made");

        for archive in archives {
            let target = tempfile::tempdir().unwrap();
            restore(target.path(), &archive[..], false, 1).unwrap();
            let conn = db::open_existing(&target.path().join(DB_FILE)).unwrap();
            let verdict: String = conn
                .query_row("PRAGMA integrity_check", [], |r| r.get(0))
                .unwrap();
            assert_eq!(verdict, "ok");
            let count = |prefix: &str| -> i64 {
                conn.query_row(
                    "SELECT count(*) FROM meta WHERE key LIKE ?1",
                    [format!("{prefix}%")],
                    |r| r.get(0),
                )
                .unwrap()
            };
            assert_eq!(count("a"), count("b"), "a transaction was cut in half");
        }
    }

    #[test]
    fn the_push_key_is_in_the_backup_so_that_the_phones_endpoints_stay_good() {
        let source = data_folder("hunter2");
        let key = ServerKey::load(source.path()).unwrap();
        let conn = db::open_existing(&source.path().join(DB_FILE)).unwrap();
        let before = crate::push::load_or_make_vapid(&conn, &key).unwrap();
        drop(conn);
        let archive = archive_of(source.path());

        let target = tempfile::tempdir().unwrap();
        restore(target.path(), &archive[..], false, 1_700_000_100).unwrap();
        let key = ServerKey::load(target.path()).unwrap();
        let conn = db::open_existing(&target.path().join(DB_FILE)).unwrap();
        // The restored server finds its key and makes no new one.
        let after = crate::push::load_or_make_vapid(&conn, &key).unwrap();
        assert_eq!(after.public_key(), before.public_key());
    }

    #[test]
    fn a_changed_file_is_refused_and_leaves_the_folder_alone() {
        let source = data_folder("hunter2");
        let archive = archive_of(source.path());
        let mut tar_bytes = Vec::new();
        zstd::stream::read::Decoder::new(&archive[..])
            .unwrap()
            .read_to_end(&mut tar_bytes)
            .unwrap();
        let at = tar_bytes
            .windows(16)
            .position(|w| w == b"blob-content-ONE")
            .unwrap();
        tar_bytes[at + 15] = b'X';
        let tampered = zstd::stream::encode_all(&tar_bytes[..], 3).unwrap();

        let target = tempfile::tempdir().unwrap();
        std::fs::write(target.path().join("keep-me"), b"old").unwrap();
        let error = restore(target.path(), &tampered[..], true, 1).unwrap_err();
        assert!(
            error.to_string().contains("blobs/space-1/ab/abcdef")
                && error.to_string().contains("hash"),
            "{error}"
        );
        assert_eq!(
            std::fs::read(target.path().join("keep-me")).unwrap(),
            b"old"
        );
        assert!(!target.path().join(DB_FILE).exists());
    }

    #[test]
    fn a_cut_short_or_foreign_file_is_refused() {
        let source = data_folder("hunter2");
        let archive = archive_of(source.path());
        let target = tempfile::tempdir().unwrap();
        for bad in [
            &archive[..archive.len() / 2],
            b"hello, this is not a backup".as_slice(),
        ] {
            let error = restore(target.path(), bad, false, 1).unwrap_err();
            assert!(matches!(error, BackupError::Invalid(_)), "{error}");
        }
        assert!(!target.path().join(DB_FILE).exists());
    }

    #[test]
    fn an_archive_that_reaches_outside_the_folder_is_refused() {
        let mut builder = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(1);
        header.set_mode(0o600);
        header.set_entry_type(tar::EntryType::Regular);
        // `append_data` refuses such a name itself; write the field by hand.
        let name = b"blobs/../../escaped";
        header.as_old_mut().name[..name.len()].copy_from_slice(name);
        header.set_cksum();
        builder.append(&header, &b"x"[..]).unwrap();
        let archive = zstd::stream::encode_all(&builder.into_inner().unwrap()[..], 3).unwrap();

        let parent = tempfile::tempdir().unwrap();
        let target = parent.path().join("data");
        let error = restore(&target, &archive[..], false, 1).unwrap_err();
        assert!(
            error.to_string().contains("leaves the data folder"),
            "{error}"
        );
        assert!(!parent.path().join("escaped").exists());
    }

    #[test]
    fn a_backup_from_a_newer_schema_is_refused() {
        let source = data_folder("hunter2");
        db::open_existing(&source.path().join(DB_FILE))
            .unwrap()
            .pragma_update(None, "user_version", 999)
            .unwrap();
        let archive = archive_of(source.path());
        let target = tempfile::tempdir().unwrap();
        let error = restore(target.path(), &archive[..], false, 1).unwrap_err();
        assert!(error.to_string().contains("newer server"), "{error}");
        assert!(!target.path().join(DB_FILE).exists());
    }

    #[test]
    fn a_folder_with_data_is_kept_unless_forced_and_then_moved_aside() {
        let source = data_folder("hunter2");
        let archive = archive_of(source.path());
        let target = data_folder("old-secret");
        let old_blob = target.path().join("blobs/space-1/top");

        let error = restore(target.path(), &archive[..], false, 1_700_000_000).unwrap_err();
        assert!(error.to_string().contains("--force"), "{error}");
        assert!(old_blob.exists(), "a refusal changes nothing");

        let restored = restore(target.path(), &archive[..], true, 1_700_000_000).unwrap();
        let aside = restored.moved_aside.unwrap();
        assert!(aside.ends_with("before-restore-20231114T221320Z"));
        assert!(aside.join("blobs/space-1/top").exists());
        assert!(aside.join(DB_FILE).exists());
        let key = ServerKey::load(target.path()).unwrap();
        let sealed: Vec<u8> = db::open_existing(&target.path().join(DB_FILE))
            .unwrap()
            .query_row("SELECT client_secret FROM providers", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            key.open(&crate::provider_context("keycloak"), &sealed)
                .unwrap(),
            "hunter2"
        );
    }

    #[test]
    fn a_folder_that_a_server_uses_is_not_restored_into() {
        let source = data_folder("hunter2");
        let archive = archive_of(source.path());
        let target = tempfile::tempdir().unwrap();
        let _server = DataLock::acquire(target.path()).unwrap();
        let error = restore(target.path(), &archive[..], true, 1).unwrap_err();
        assert!(
            matches!(error, BackupError::Lock(LockError::InUse(_))),
            "{error}"
        );
        assert!(!target.path().join(DB_FILE).exists());
    }

    #[test]
    fn a_backup_file_is_private_and_never_replaces_another() {
        let data = data_folder("hunter2");
        let out = tempfile::tempdir().unwrap();
        let file = out.path().join("family.tar.zst");
        let target = Target::parse(file.to_str().unwrap()).unwrap();
        let made = backup(data.path(), &target, None, 1_700_000_000).unwrap();
        assert_eq!(made.path.as_deref(), Some(file.as_path()));
        assert!(made.bytes > 0);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let first = std::fs::read(&file).unwrap();
        let error = backup(data.path(), &target, None, 1_700_000_001).unwrap_err();
        assert!(matches!(error, BackupError::Exists(_)), "{error}");
        assert_eq!(std::fs::read(&file).unwrap(), first);
        // Nothing but the backup is left in the folder.
        assert_eq!(std::fs::read_dir(out.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_target_is_a_directory_or_a_name_that_says_what_it_is() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            Target::parse(dir.path().to_str().unwrap()),
            Ok(Target::Directory(_))
        ));
        assert!(Target::parse("somewhere/new.tar.zst").is_ok());
        assert!(Target::parse("somewhere/new.zip").is_err());
        let data = data_folder("s");
        let file = Target::File(dir.path().join("a.tar.zst"));
        assert!(
            backup(data.path(), &file, Some(3), 1).is_err(),
            "--keep needs a directory"
        );
        let target = Target::Directory(dir.path().to_owned());
        assert!(backup(data.path(), &target, Some(0), 1).is_err());
    }

    #[test]
    fn keep_deletes_only_the_backups_this_command_made() {
        let data = data_folder("s");
        let dir = tempfile::tempdir().unwrap();
        // Files that must survive: a lookalike with the wrong content, other
        // names, a folder named like a backup.
        let impostor = dir.path().join("lafamilia-20000101T000000Z.tar.zst");
        std::fs::write(&impostor, b"not a zstd frame").unwrap();
        let other = dir.path().join("lafamilia-20000101T000000Z.tar.zst.old");
        std::fs::write(&other, b"x").unwrap();
        let notes = dir.path().join("notes.txt");
        std::fs::write(&notes, b"x").unwrap();
        let folder = dir.path().join("lafamilia-20000102T000000Z.tar.zst");
        std::fs::create_dir(&folder).unwrap();

        let target = Target::Directory(dir.path().to_owned());
        let mut made = Vec::new();
        for n in 0..4 {
            let m = backup(data.path(), &target, Some(2), 1_700_000_000 + n).unwrap();
            made.push(m.path.unwrap());
            if n == 3 {
                assert_eq!(m.removed.len(), 1);
            }
        }
        assert!(!made[0].exists() && !made[1].exists());
        assert!(made[2].exists() && made[3].exists());
        assert!(impostor.exists() && other.exists() && notes.exists() && folder.exists());
    }
}
