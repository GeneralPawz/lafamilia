//! The data folder and the database are for the server's user alone. The
//! process's umask decides what a plain `create_dir` or `open` gives, and a
//! common one (022) leaves the family's data readable by every user of the
//! machine, so the modes are set here and not left to it.

use std::io;
use std::path::Path;

/// The files SQLite keeps for one database. The `-wal` and `-shm` files take
/// the mode of the database file when SQLite makes them.
const DB_FILES: [&str; 3] = ["lafamilia.db", "lafamilia.db-wal", "lafamilia.db-shm"];

/// Makes the data folder (0700) and tightens one that is there already and
/// belongs to this process's user, together with the database files in it.
/// A folder of somebody else's is left as it is: this user may not change it,
/// and the server fails later where it cannot write.
#[cfg(unix)]
pub(crate) fn data_dir(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};

    let existed = path.is_dir();
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true).mode(0o700);
    builder.create(path)?;
    // A file made here belongs to the process's user: the one way to learn
    // who that is without the platform's C library.
    let mine = {
        let probe = tempfile::NamedTempFile::new_in(path)?;
        probe.as_file().metadata()?.uid()
    };
    if path.metadata()?.uid() != mine {
        return Ok(());
    }
    if existed {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    for name in DB_FILES {
        let file = path.join(name);
        match file.metadata() {
            Ok(meta) if meta.uid() == mine => {
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))?;
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(not(unix))]
pub(crate) fn data_dir(path: &Path) -> io::Result<()> {
    std::fs::create_dir_all(path)
}

/// Makes the database file (0600) when it is not there yet, so that SQLite
/// opens a file that is private from the first byte.
#[cfg(unix)]
pub(crate) fn database(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;

    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
    {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => Err(e),
        _ => Ok(()),
    }
}

#[cfg(not(unix))]
pub(crate) fn database(_path: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn mode(path: &Path) -> u32 {
        path.metadata().unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn a_new_folder_and_database_are_private() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("a/b");
        data_dir(&data).unwrap();
        database(&data.join("lafamilia.db")).unwrap();
        assert_eq!(mode(&data), 0o700);
        assert_eq!(mode(&data.join("lafamilia.db")), 0o600);
    }

    #[test]
    fn an_open_folder_of_ours_is_tightened_with_its_database_files() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("lafamilia");
        std::fs::create_dir(&data).unwrap();
        std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o755)).unwrap();
        for name in DB_FILES {
            std::fs::write(data.join(name), b"").unwrap();
            std::fs::set_permissions(data.join(name), std::fs::Permissions::from_mode(0o644))
                .unwrap();
        }
        data_dir(&data).unwrap();
        assert_eq!(mode(&data), 0o700);
        for name in DB_FILES {
            assert_eq!(mode(&data.join(name)), 0o600, "{name}");
        }
        // The probe leaves nothing behind.
        assert_eq!(std::fs::read_dir(&data).unwrap().count(), 3);
    }
}
