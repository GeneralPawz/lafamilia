//! Photos.
//!
//! A photo is an immutable file that a space keeps under the lowercase hex
//! SHA-256 of its bytes: `<data>/blobs/<space>/<aa>/<hash>`. The database
//! holds a row for each (space, hash, size, type, who, when), which is what
//! the household's quota adds up and what a clean-up walks.
//!
//! The server believes nobody about what a file is: the type comes from the
//! first bytes, the name is checked against the bytes, and the size limit is
//! enforced while the body is read, not after. A file is written to a
//! temporary file, flushed to disk and renamed into place, so a reader sees
//! all of a photo or none of it.
//!
//! Records mention photos in a field `photo` or `photos`. A photo that no
//! live record of its space mentions for 30 days is deleted by the clean-up;
//! one that is mentioned again before that stays.

use std::collections::HashSet;
use std::io;
use std::path::{Path as FsPath, PathBuf};

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;
use futures_util::StreamExt;
use lafamilia_api::{
    BLOB_GRACE_SECONDS, MAX_BLOB_BYTES, SNIFF_BYTES, hex_lower, is_blob_hash, sniff_image,
};
use lafamilia_sync::{Op, Record};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::AppState;
use crate::auth::Caller;
use crate::error::ApiError;
use crate::family::{access, bad_request, forbidden, not_found};
use crate::secrets;

/// Where files wait until they are whole.
const TMP: &str = ".tmp";

/// The folder of all photos.
pub(crate) fn root(data_dir: &FsPath) -> PathBuf {
    data_dir.join("blobs")
}

fn file_of(data_dir: &FsPath, space: &str, hash: &str) -> PathBuf {
    root(data_dir).join(space).join(&hash[..2]).join(hash)
}

/// A folder that only the server's own user may enter.
fn make_dir(path: &FsPath) -> io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

/// Makes the folder of photos, closed to everybody but the server's user,
/// and empties what an earlier run left half written.
pub(crate) fn prepare(data_dir: &FsPath) -> io::Result<()> {
    let root = root(data_dir);
    make_dir(&root)?;
    let tmp = root.join(TMP);
    match std::fs::remove_dir_all(&tmp) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    make_dir(&tmp)
}

/// Removes every photo file of a space, for a space that is gone. The
/// clean-up does the same for any space the database no longer knows.
pub fn remove_space_files(data_dir: &FsPath, space: &str) -> io::Result<()> {
    // A space id is never a path.
    if space.is_empty() || space.starts_with('.') || space.contains(['/', '\\']) {
        return Ok(());
    }
    match std::fs::remove_dir_all(root(data_dir).join(space)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn too_large() -> ApiError {
    ApiError::new(
        StatusCode::PAYLOAD_TOO_LARGE,
        "too_large",
        format!(
            "a photo weighs at most {} MB",
            MAX_BLOB_BYTES / (1024 * 1024)
        ),
    )
}

fn unsupported() -> ApiError {
    ApiError::new(
        StatusCode::UNSUPPORTED_MEDIA_TYPE,
        "unsupported_type",
        "a photo is a JPEG, PNG or WebP picture",
    )
}

fn over_quota() -> ApiError {
    ApiError::new(
        StatusCode::INSUFFICIENT_STORAGE,
        "quota",
        "the household's room for photos is full",
    )
}

fn io_error(error: io::Error) -> ApiError {
    tracing::error!(%error, "a photo could not be written");
    ApiError::internal()
}

fn checked_hash(hash: &str) -> Result<(), ApiError> {
    if is_blob_hash(hash) {
        Ok(())
    } else {
        Err(bad_request(
            "invalid_hash",
            "a photo is named by 64 lowercase hex digits",
        ))
    }
}

/// What a household keeps, in bytes.
fn used_by(conn: &Connection, household: &str) -> rusqlite::Result<u64> {
    let bytes: i64 = conn.query_row(
        "SELECT COALESCE(SUM(b.bytes), 0) FROM blobs b
         JOIN spaces s ON s.id = b.space_id WHERE s.household_id = ?1",
        [household],
        |row| row.get(0),
    )?;
    Ok(bytes.max(0) as u64)
}

fn household_of(conn: &Connection, space: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT household_id FROM spaces WHERE id = ?1",
        [space],
        |row| row.get(0),
    )
    .optional()
}

fn has_row(conn: &Connection, space: &str, hash: &str) -> rusqlite::Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM blobs WHERE space_id = ?1 AND hash = ?2",
            [space, hash],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// A file in the temporary folder that is removed unless it was moved.
struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Moves a finished file into its place and makes the move durable.
fn place(from: &FsPath, to: &FsPath) -> io::Result<()> {
    let parent = to.parent().ok_or_else(|| io::Error::other("no folder"))?;
    make_dir(parent)?;
    std::fs::rename(from, to)?;
    #[cfg(unix)]
    std::fs::File::open(parent)?.sync_all()?;
    Ok(())
}

/// `PUT /v1/spaces/{space}/blobs/{hash}`: stores a photo. The body is the
/// picture's bytes. Members who may edit the space may; guests may not.
/// Storing what is already there changes nothing (200); a new photo is
/// answered with 201.
pub async fn put(
    State(state): State<AppState>,
    caller: Caller,
    Path((space, hash)): Path<(String, String)>,
    headers: HeaderMap,
    body: Body,
) -> Result<StatusCode, ApiError> {
    checked_hash(&hash)?;
    let declared = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    if declared.is_some_and(|length| length > MAX_BLOB_BYTES as u64) {
        return Err(too_large());
    }
    let person = caller.person.id;
    let quota = state.config.blob_quota_bytes;
    let data = state.config.data_dir.clone();

    // Before a byte is read: may this person add, is it there already, is
    // there room.
    let have = {
        let (space, hash, person, data) =
            (space.clone(), hash.clone(), person.clone(), data.clone());
        state
            .db
            .call(move |conn| {
                match access(conn, &space, &person)? {
                    None => return Ok(Err(not_found("space"))),
                    Some(false) => return Ok(Err(forbidden("guests read and do not add photos"))),
                    Some(true) => {}
                }
                let have = has_row(conn, &space, &hash)?;
                if have && file_of(&data, &space, &hash).is_file() {
                    return Ok(Ok(true));
                }
                let household = household_of(conn, &space)?.unwrap_or_default();
                let needed = if have { 0 } else { declared.unwrap_or(0) };
                if used_by(conn, &household)?.saturating_add(needed) > quota {
                    return Ok(Err(over_quota()));
                }
                Ok(Ok(false))
            })
            .await??
    };
    if have {
        return Ok(StatusCode::OK);
    }

    let tmp = Temp(
        root(&state.config.data_dir)
            .join(TMP)
            .join(secrets::new_id()),
    );
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = tokio::fs::File::from_std(options.open(&tmp.0).map_err(io_error)?);

    let mut stream = body.into_data_stream();
    let mut hasher = Sha256::new();
    let mut total = 0usize;
    let mut head = Vec::with_capacity(SNIFF_BYTES);
    let mut kind = None;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| bad_request("invalid_body", "the body could not be read"))?;
        total += chunk.len();
        if total > MAX_BLOB_BYTES {
            return Err(too_large());
        }
        if kind.is_none() {
            let want = SNIFF_BYTES - head.len();
            head.extend(chunk.iter().take(want));
            if head.len() == SNIFF_BYTES {
                kind = Some(sniff_image(&head).ok_or_else(unsupported)?);
            }
        }
        hasher.update(&chunk);
        file.write_all(&chunk).await.map_err(io_error)?;
    }
    let kind = match kind {
        Some(kind) => kind,
        None => sniff_image(&head).ok_or_else(unsupported)?,
    };
    file.flush().await.map_err(io_error)?;
    file.sync_all().await.map_err(io_error)?;
    drop(file);
    if hex_lower(hasher.finalize().as_ref()) != hash {
        return Err(bad_request(
            "wrong_hash",
            "the bytes are not the photo that its name says",
        ));
    }

    let now = state.clock.now();
    let created = state
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            match access(&tx, &space, &person)? {
                None => return Ok(Err(not_found("space"))),
                Some(false) => return Ok(Err(forbidden("guests read and do not add photos"))),
                Some(true) => {}
            }
            let household = household_of(&tx, &space)?.unwrap_or_default();
            let known = has_row(&tx, &space, &hash)?;
            if !known {
                if used_by(&tx, &household)?.saturating_add(total as u64) > quota {
                    return Ok(Err(over_quota()));
                }
                tx.execute(
                    "INSERT INTO blobs (space_id, hash, bytes, media_type, author_id, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![space, hash, total as i64, kind, person, now],
                )?;
            }
            // The row commits only once the file is in place.
            if let Err(error) = place(&tmp.0, &file_of(&data, &space, &hash)) {
                return Ok(Err(io_error(error)));
            }
            tx.commit()?;
            Ok(Ok(!known))
        })
        .await??;
    Ok(if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    })
}

struct Found {
    media_type: String,
    bytes: u64,
    path: PathBuf,
}

async fn find(
    state: &AppState,
    caller: Caller,
    space: String,
    hash: String,
) -> Result<Found, ApiError> {
    checked_hash(&hash)?;
    let person = caller.person.id;
    let data = state.config.data_dir.clone();
    let found = state
        .db
        .call(move |conn| {
            if access(conn, &space, &person)?.is_none() {
                return Ok(None);
            }
            let row: Option<(String, i64)> = conn
                .query_row(
                    "SELECT media_type, bytes FROM blobs WHERE space_id = ?1 AND hash = ?2",
                    [&space, &hash],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            Ok(row.map(|(media_type, bytes)| Found {
                media_type,
                bytes: bytes.max(0) as u64,
                path: file_of(&data, &space, &hash),
            }))
        })
        .await?;
    found.ok_or_else(|| not_found("photo"))
}

/// The answer's headers. A photo never changes, so a phone may keep it for
/// good, but nobody else's cache may. Nothing here lets a browser run it:
/// the type is an image's and sniffing is off.
fn answer(status: StatusCode, found: &Found, hash: &str, body: Body) -> Response {
    let mut response = Response::new(body);
    *response.status_mut() = status;
    let headers = response.headers_mut();
    let fixed = |text: &str| HeaderValue::from_str(text).expect("a header value");
    headers.insert(header::CONTENT_TYPE, fixed(&found.media_type));
    headers.insert(header::CONTENT_DISPOSITION, fixed("inline"));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, fixed("nosniff"));
    headers.insert(
        header::CACHE_CONTROL,
        fixed("private, max-age=31536000, immutable"),
    );
    headers.insert(header::ETAG, fixed(&format!("\"{hash}\"")));
    response
}

fn matches_etag(headers: &HeaderMap, hash: &str) -> bool {
    headers
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|text| {
            text.split(',')
                .map(str::trim)
                .any(|tag| tag == "*" || tag.trim_start_matches("W/").trim_matches('"') == hash)
        })
}

/// `GET /v1/spaces/{space}/blobs/{hash}`: the photo, for the space's members.
pub async fn get(
    State(state): State<AppState>,
    caller: Caller,
    Path((space, hash)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let found = find(&state, caller, space, hash.clone()).await?;
    if matches_etag(&headers, &hash) {
        return Ok(answer(
            StatusCode::NOT_MODIFIED,
            &found,
            &hash,
            Body::empty(),
        ));
    }
    let bytes = match tokio::fs::read(&found.path).await {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(not_found("photo")),
        Err(e) => return Err(io_error(e)),
    };
    Ok(answer(StatusCode::OK, &found, &hash, Body::from(bytes)))
}

/// `HEAD /v1/spaces/{space}/blobs/{hash}`: whether the server has the photo
/// in full, with the headers of a `GET`.
pub async fn head(
    State(state): State<AppState>,
    caller: Caller,
    Path((space, hash)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let found = find(&state, caller, space, hash.clone()).await?;
    match tokio::fs::metadata(&found.path).await {
        Ok(meta) if meta.is_file() => {}
        _ => return Err(not_found("photo")),
    }
    let mut response = answer(StatusCode::OK, &found, &hash, Body::empty());
    response
        .headers_mut()
        .insert(header::CONTENT_LENGTH, HeaderValue::from(found.bytes));
    Ok(response)
}

// --- clean-up ---------------------------------------------------------------

/// The photos that the live records of a space mention. A record that is
/// gone mentions nothing; a field that is not a hash is no mention.
fn mentioned(conn: &Connection, space: &str) -> rusqlite::Result<HashSet<String>> {
    let records: Vec<String> = conn
        .prepare(
            "SELECT DISTINCT record FROM changes
             WHERE space_id = ?1 AND json_extract(body, '$.field') IN ('photo', 'photos')",
        )?
        .query_map([space], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut found = HashSet::new();
    for id in records {
        let mut record = Record::default();
        let mut ops =
            conn.prepare("SELECT body FROM changes WHERE space_id = ?1 AND record = ?2")?;
        let mut rows = ops.query(params![space, id])?;
        while let Some(row) = rows.next()? {
            if let Ok(op) = serde_json::from_str::<Op>(&row.get::<_, String>(0)?) {
                record.apply(op.stamp, &op.change);
            }
        }
        if record.is_gone() {
            continue;
        }
        for field in ["photo", "photos"] {
            match record.get(field) {
                Some(serde_json::Value::String(hash)) => {
                    found.insert(hash.clone());
                }
                Some(serde_json::Value::Array(list)) => {
                    found.extend(list.iter().filter_map(|v| v.as_str()).map(str::to_owned));
                }
                _ => {}
            }
        }
    }
    found.retain(|hash| is_blob_hash(hash));
    Ok(found)
}

/// Deletes the photos that no live record has mentioned for 30 days, and the
/// files of spaces that are gone. Returns how many photos were deleted. The
/// first run that finds a photo unmentioned starts its 30 days; a run that
/// finds it mentioned again clears them.
pub(crate) fn collect_garbage(
    conn: &mut Connection,
    data_dir: &FsPath,
    now: i64,
) -> rusqlite::Result<usize> {
    let tx = conn.transaction()?;
    let spaces: Vec<String> = tx
        .prepare("SELECT DISTINCT space_id FROM blobs")?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut doomed = Vec::new();
    for space in spaces {
        let mentioned = mentioned(&tx, &space)?;
        let rows: Vec<(String, Option<i64>)> = tx
            .prepare("SELECT hash, unreferenced_since FROM blobs WHERE space_id = ?1")?
            .query_map([&space], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (hash, since) in rows {
            let key = params![space, hash];
            match (mentioned.contains(&hash), since) {
                (true, None) => {}
                (true, Some(_)) => {
                    tx.execute(
                        "UPDATE blobs SET unreferenced_since = NULL WHERE space_id = ?1 AND hash = ?2",
                        key,
                    )?;
                }
                (false, None) => {
                    tx.execute(
                        "UPDATE blobs SET unreferenced_since = ?3 WHERE space_id = ?1 AND hash = ?2",
                        params![space, hash, now],
                    )?;
                }
                (false, Some(since)) if now.saturating_sub(since) >= BLOB_GRACE_SECONDS => {
                    tx.execute("DELETE FROM blobs WHERE space_id = ?1 AND hash = ?2", key)?;
                    doomed.push((space.clone(), hash));
                }
                (false, Some(_)) => {}
            }
        }
    }
    tx.commit()?;
    for (space, hash) in &doomed {
        let path = file_of(data_dir, space, hash);
        if let Err(error) = std::fs::remove_file(&path)
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(%error, "a photo's file could not be deleted");
        }
    }
    sweep_removed_spaces(conn, data_dir)?;
    Ok(doomed.len())
}

/// The files of a space that no longer exists go with it.
fn sweep_removed_spaces(conn: &Connection, data_dir: &FsPath) -> rusqlite::Result<()> {
    let Ok(entries) = std::fs::read_dir(root(data_dir)) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == TMP || !entry.path().is_dir() {
            continue;
        }
        let known = conn
            .query_row("SELECT 1 FROM spaces WHERE id = ?1", [&name], |_| Ok(()))
            .optional()?
            .is_some();
        if !known && let Err(error) = std::fs::remove_dir_all(entry.path()) {
            tracing::warn!(%error, "the photos of a removed space could not be deleted");
        }
    }
    Ok(())
}
