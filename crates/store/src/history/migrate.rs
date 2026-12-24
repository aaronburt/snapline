use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior};

use super::HistoryError;

pub const CURRENT_VERSION: u32 = 7;
pub const BUSY_TIMEOUT: Duration = Duration::from_millis(5000);

const MIGRATIONS: &[&str] = &[
    include_str!("../../migrations/0001_init.sql"),
    include_str!("../../migrations/0002_upload_etag.sql"),
    include_str!("../../migrations/0003_capture_sequence.sql"),
    include_str!("../../migrations/0004_files.sql"),
    include_str!("../../migrations/0005_revisions.sql"),
    include_str!("../../migrations/0006_upload_jobs.sql"),
    include_str!("../../migrations/0007_text_index.sql"),
];
static MIGRATION_LOCK: Mutex<()> = Mutex::new(());

pub fn open_write(path: &Path) -> Result<Connection, HistoryError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(HistoryError::Folder)?;
        }
    }
    let mut connection = Connection::open(path)?;
    configure(&connection)?;
    let mode: String = connection.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(HistoryError::JournalMode(mode));
    }
    migrate(&mut connection)?;
    Ok(connection)
}

pub fn open_read(path: &Path) -> Result<Connection, HistoryError> {
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    configure(&connection)?;
    let found = schema_version(&connection)?;
    if found > CURRENT_VERSION {
        return Err(HistoryError::FutureSchema {
            found,
            supported: CURRENT_VERSION,
        });
    }
    if found < CURRENT_VERSION {
        return Err(HistoryError::StaleSchema {
            found,
            required: CURRENT_VERSION,
        });
    }
    Ok(connection)
}

pub fn schema_version(connection: &Connection) -> Result<u32, HistoryError> {
    let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    u32::try_from(version).map_err(|_| HistoryError::InvalidSchemaVersion(version))
}

pub fn migrate(connection: &mut Connection) -> Result<(), HistoryError> {
    migrate_with(connection, MIGRATIONS)
}

fn migrate_with(connection: &mut Connection, migrations: &[&str]) -> Result<(), HistoryError> {
    let _guard = MIGRATION_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let target = u32::try_from(migrations.len()).unwrap_or(u32::MAX);
    let found = schema_version(connection)?;
    if found > target {
        return Err(HistoryError::FutureSchema {
            found,
            supported: target,
        });
    }
    if found == target {
        return Ok(());
    }
    if found > 0 {
        backup(connection)?;
    }
    if let Err(error) = connection.pragma_update(None, "foreign_keys", false) {
        let _ = connection.pragma_update(None, "foreign_keys", true);
        return Err(error.into());
    }
    let migration_result = (|| {
        let foreign_keys: i64 =
            connection.query_row("PRAGMA foreign_keys", [], |row| row.get(0))?;
        if foreign_keys != 0 {
            return Err(HistoryError::ForeignKeys);
        }
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for version in (found + 1)..=target {
            let migration = migrations
                .get((version - 1) as usize)
                .copied()
                .ok_or(HistoryError::MissingMigration(version))?;
            transaction.execute_batch(migration)?;
            transaction.pragma_update(None, "user_version", version)?;
        }
        let violation = transaction
            .query_row("PRAGMA foreign_key_check", [], |_| Ok(()))
            .optional()?;
        if violation.is_some() {
            return Err(HistoryError::ForeignKeys);
        }
        transaction.commit()?;
        Ok(())
    })();
    let restore_result = (|| {
        connection.pragma_update(None, "foreign_keys", true)?;
        let foreign_keys: i64 =
            connection.query_row("PRAGMA foreign_keys", [], |row| row.get(0))?;
        if foreign_keys != 1 {
            return Err(HistoryError::ForeignKeys);
        }
        Ok(())
    })();
    migration_result?;
    restore_result
}

fn backup(connection: &Connection) -> Result<(), HistoryError> {
    let database: String = connection.query_row("PRAGMA database_list", [], |row| row.get(2))?;
    if database.is_empty() {
        return Ok(());
    }
    let mut backup = std::ffi::OsString::from(database);
    backup.push(".bak");
    let backup = std::path::PathBuf::from(backup);
    if backup.exists() {
        std::fs::remove_file(&backup).map_err(HistoryError::Backup)?;
    }
    connection.execute("VACUUM INTO ?1", [backup.to_string_lossy().as_ref()])?;
    Ok(())
}

fn configure(connection: &Connection) -> Result<(), HistoryError> {
    connection.pragma_update(None, "foreign_keys", true)?;
    connection.busy_timeout(BUSY_TIMEOUT)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn database() -> (tempfile::TempDir, std::path::PathBuf) {
        let directory = tempdir().expect("temp directory");
        let path = directory.path().join("history.db");
        (directory, path)
    }

    #[test]
    fn an_empty_database_is_migrated_to_the_current_version() {
        let (_directory, path) = database();
        let connection = open_write(&path).expect("open");
        assert_eq!(
            schema_version(&connection).expect("version"),
            CURRENT_VERSION
        );
        let count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('capture', 'upload')",
                [],
                |row| row.get(0),
            )
            .expect("count tables");
        assert_eq!(count, 2);
        let index: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name IN ('capture_created', 'upload_capture')",
                [],
                |row| row.get(0),
            )
            .expect("count indexes");
        assert_eq!(index, 2);
        let fts: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name = 'capture_fts'",
                [],
                |row| row.get(0),
            )
            .expect("count fts");
        assert_eq!(fts, 1);
    }

    #[test]
    fn wal_and_foreign_keys_are_enabled() {
        let (_directory, path) = database();
        let connection = open_write(&path).expect("open");
        let mode: String = connection
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .expect("journal mode");
        assert_eq!(mode, "wal");
        let foreign_keys: i64 = connection
            .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
            .expect("foreign keys");
        assert_eq!(foreign_keys, 1);
    }

    #[test]
    fn migration_two_adds_the_etag_column_and_keeps_existing_rows() {
        let (_directory, path) = database();
        let connection = Connection::open(&path).expect("open version one");
        connection
            .execute_batch(include_str!("../../migrations/0001_init.sql"))
            .expect("version one schema");
        connection
            .pragma_update(None, "user_version", 1)
            .expect("version one");
        connection
            .execute(
                "INSERT INTO capture (id, kind, path, bytes, created_at) VALUES (1, 'image', 'C:\\shot.png', 12, 1)",
                [],
            )
            .expect("capture");
        connection
            .execute(
                "INSERT INTO upload (id, capture_id, dest_id, state, url, attempts, updated_at) VALUES (1, 1, 'imgur', 'done', 'https://example.com/shot.png', 1, 2)",
                [],
            )
            .expect("upload");
        drop(connection);

        let connection = open_write(&path).expect("migrate");
        assert_eq!(
            schema_version(&connection).expect("version"),
            CURRENT_VERSION
        );
        let (url, etag): (Option<String>, Option<String>) = connection
            .query_row("SELECT url, etag FROM upload WHERE id = 1", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .expect("upload row");
        assert_eq!(url.as_deref(), Some("https://example.com/shot.png"));
        assert_eq!(etag, None);
        let captures: i64 = connection
            .query_row("SELECT COUNT(*) FROM capture", [], |row| row.get(0))
            .expect("capture count");
        assert_eq!(captures, 1);
    }

    #[test]
    fn a_future_schema_is_refused() {
        let (_directory, path) = database();
        let connection = open_write(&path).expect("open");
        connection
            .pragma_update(None, "user_version", CURRENT_VERSION + 1)
            .expect("bump version");
        drop(connection);
        assert!(matches!(
            open_write(&path),
            Err(HistoryError::FutureSchema { .. })
        ));
    }

    #[test]
    fn migration_four_preserves_uploads_and_backs_up_version_three() {
        let (_directory, path) = database();
        let connection = Connection::open(&path).expect("open version three");
        for migration in &MIGRATIONS[..3] {
            connection.execute_batch(migration).expect("seed schema");
        }
        connection
            .pragma_update(None, "user_version", 3)
            .expect("version");
        connection.execute_batch(
            "INSERT INTO capture (id, kind, path, bytes, created_at) VALUES (7, 'image', 'shot.png', 10, 1);
             INSERT INTO upload (id, capture_id, dest_id, state, updated_at) VALUES (9, 7, 'sftp', 'done', 2);
             INSERT INTO capture_fts (rowid, name) VALUES (7, 'shot.png');",
        ).expect("seed history");
        drop(connection);

        let upgraded = open_write(&path).expect("upgrade");
        let row: (String, bool, i64, i64) = upgraded
            .query_row(
                "SELECT capture.origin, capture.owned, upload.sent, upload.total
             FROM capture JOIN upload ON upload.capture_id = capture.id
             WHERE capture.id = 7 AND upload.id = 9",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .expect("preserved upload");
        assert_eq!(row, ("capture".to_owned(), true, 0, 0));
        let indexed: i64 = upgraded
            .query_row(
                "SELECT rowid FROM capture_fts WHERE capture_fts MATCH 'shot'",
                [],
                |row| row.get(0),
            )
            .expect("preserved search index");
        assert_eq!(indexed, 7);

        let backup = Connection::open_with_flags(
            path.with_extension("db.bak"),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .expect("open backup");
        assert_eq!(schema_version(&backup).expect("backup version"), 3);
        let uploads: i64 = backup
            .query_row("SELECT count(*) FROM upload", [], |row| row.get(0))
            .expect("backup uploads");
        assert_eq!(uploads, 1);
    }

    #[test]
    fn migration_five_gives_every_existing_capture_a_first_revision() {
        let (_directory, path) = database();
        let connection = Connection::open(&path).expect("open version four");
        for migration in &MIGRATIONS[..4] {
            connection.execute_batch(migration).expect("seed schema");
        }
        connection
            .pragma_update(None, "user_version", 4)
            .expect("version");
        connection
            .execute_batch(
                "INSERT INTO capture (id, kind, path, bytes, width, height, created_at) VALUES (7, 'image', 'shot.png', 10, 4, 3, 1);
                 INSERT INTO capture (id, kind, path, bytes, created_at) VALUES (8, 'video', 'clip.mp4', 20, 2);
                 INSERT INTO upload (id, capture_id, dest_id, state, updated_at) VALUES (9, 7, 'sftp', 'done', 2);
                 INSERT INTO capture_sequence (last_id) VALUES (8);",
            )
            .expect("seed history");
        drop(connection);

        let upgraded = open_write(&path).expect("upgrade");
        let mut statement = upgraded
            .prepare(
                "SELECT c.id, c.current_revision, c.operation_id, r.revision, r.path, r.bytes, r.width, r.height
                 FROM capture c JOIN capture_revision r ON r.capture_id = c.id ORDER BY c.id",
            )
            .expect("prepare");
        let rows: Vec<(
            i64,
            i64,
            Option<String>,
            i64,
            String,
            i64,
            Option<i64>,
            Option<i64>,
        )> = statement
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                ))
            })
            .expect("query")
            .map(|row| row.expect("row"))
            .collect();
        assert_eq!(
            rows,
            vec![
                (7, 1, None, 1, "shot.png".to_owned(), 10, Some(4), Some(3)),
                (8, 1, None, 1, "clip.mp4".to_owned(), 20, None, None),
            ]
        );
        let uploads: i64 = upgraded
            .query_row("SELECT count(*) FROM upload", [], |row| row.get(0))
            .expect("uploads");
        assert_eq!(uploads, 1);
        let backup = Connection::open_with_flags(
            path.with_extension("db.bak"),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .expect("open backup");
        assert_eq!(schema_version(&backup).expect("backup version"), 4);
    }

    #[test]
    fn two_captures_cannot_share_an_operation_identifier() {
        let (_directory, path) = database();
        let connection = open_write(&path).expect("open");
        connection
            .execute(
                "INSERT INTO capture (id, kind, path, bytes, created_at, operation_id) VALUES (1, 'image', 'a.png', 1, 1, 'op')",
                [],
            )
            .expect("first");
        assert!(connection
            .execute(
                "INSERT INTO capture (id, kind, path, bytes, created_at, operation_id) VALUES (2, 'image', 'b.png', 1, 1, 'op')",
                [],
            )
            .is_err());
        connection
            .execute_batch(
                "INSERT INTO capture (id, kind, path, bytes, created_at) VALUES (3, 'image', 'c.png', 1, 1);
                 INSERT INTO capture (id, kind, path, bytes, created_at) VALUES (4, 'image', 'd.png', 1, 1);",
            )
            .expect("captures without an operation are unconstrained");
    }

    #[test]
    fn migration_six_adds_the_job_table_without_touching_existing_rows() {
        let (_directory, path) = database();
        let connection = Connection::open(&path).expect("open version five");
        for migration in &MIGRATIONS[..5] {
            connection.execute_batch(migration).expect("seed schema");
        }
        connection
            .pragma_update(None, "user_version", 5)
            .expect("version");
        connection
            .execute_batch(
                "INSERT INTO capture (id, kind, path, bytes, created_at) VALUES (7, 'image', 'shot.png', 10, 1);
                 INSERT INTO upload (id, capture_id, dest_id, state, updated_at) VALUES (9, 7, 'sftp', 'done', 2);",
            )
            .expect("seed history");
        drop(connection);

        let upgraded = open_write(&path).expect("upgrade");
        assert_eq!(schema_version(&upgraded).expect("version"), CURRENT_VERSION);
        let uploads: i64 = upgraded
            .query_row("SELECT count(*) FROM upload", [], |row| row.get(0))
            .expect("uploads");
        let jobs: i64 = upgraded
            .query_row("SELECT count(*) FROM upload_job", [], |row| row.get(0))
            .expect("jobs");
        assert_eq!((uploads, jobs), (1, 0));
        let paused: i64 = upgraded
            .query_row("SELECT paused FROM upload_queue_state", [], |row| {
                row.get(0)
            })
            .expect("queue state");
        assert_eq!(paused, 0);
        let rejected = upgraded.execute(
            "INSERT INTO upload_job (dest_id, config_fingerprint, file_name, content_type, file_path, file_len, file_modified_ms, state, created_at, updated_at) VALUES ('d', 'f', 'a', 'x', 'p', 1, 1, 'bogus', 1, 1)",
            [],
        );
        assert!(rejected.is_err());
    }

    #[test]
    fn the_migration_list_matches_the_current_version() {
        assert_eq!(MIGRATIONS.len(), CURRENT_VERSION as usize);
    }

    #[test]
    fn a_new_database_leaves_no_backup() {
        let (_directory, path) = database();
        let _connection = open_write(&path).expect("open");
        assert!(!path.with_extension("db.bak").exists());
    }

    #[test]
    fn migration_four_keeps_every_upload_of_a_capture_and_its_cascade() {
        let (_directory, path) = database();
        let connection = Connection::open(&path).expect("open version three");
        for migration in &MIGRATIONS[..3] {
            connection.execute_batch(migration).expect("seed schema");
        }
        connection
            .pragma_update(None, "user_version", 3)
            .expect("version");
        connection
            .execute_batch(
                "INSERT INTO capture (id, kind, path, bytes, created_at) VALUES (7, 'image', 'shot.png', 10, 1);
                 INSERT INTO capture (id, kind, path, bytes, created_at) VALUES (8, 'video', 'clip.mp4', 20, 2);
                 INSERT INTO upload (id, capture_id, dest_id, state, url, updated_at) VALUES (1, 7, 'imgur', 'done', 'https://example.com/a', 2);
                 INSERT INTO upload (id, capture_id, dest_id, state, error, updated_at) VALUES (2, 7, 's3', 'failed', 'refused', 3);
                 INSERT INTO upload (id, capture_id, dest_id, state, updated_at) VALUES (3, 7, 'sftp', 'cancelled', 4);
                 INSERT INTO upload (id, capture_id, dest_id, state, updated_at) VALUES (4, 8, 'sftp', 'done', 5);",
            )
            .expect("seed history");
        drop(connection);

        let upgraded = open_write(&path).expect("upgrade");
        let mut statement = upgraded
            .prepare("SELECT id, capture_id, dest_id, state, url, error FROM upload ORDER BY id")
            .expect("prepare");
        let uploads: Vec<(i64, i64, String, String, Option<String>, Option<String>)> = statement
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            })
            .expect("query")
            .map(|row| row.expect("row"))
            .collect();
        assert_eq!(
            uploads,
            vec![
                (
                    1,
                    7,
                    "imgur".to_owned(),
                    "done".to_owned(),
                    Some("https://example.com/a".to_owned()),
                    None
                ),
                (
                    2,
                    7,
                    "s3".to_owned(),
                    "failed".to_owned(),
                    None,
                    Some("refused".to_owned())
                ),
                (3, 7, "sftp".to_owned(), "cancelled".to_owned(), None, None),
                (4, 8, "sftp".to_owned(), "done".to_owned(), None, None),
            ]
        );
        drop(statement);
        upgraded
            .execute("DELETE FROM capture WHERE id = 7", [])
            .expect("delete capture");
        let remaining: i64 = upgraded
            .query_row("SELECT count(*) FROM upload", [], |row| row.get(0))
            .expect("count");
        assert_eq!(remaining, 1);
    }

    #[test]
    fn a_failed_migration_rolls_back_and_restores_foreign_keys() {
        let (_directory, path) = database();
        let mut connection = open_write(&path).expect("open");
        connection
            .execute_batch(
                "INSERT INTO capture (id, kind, path, bytes, created_at) VALUES (7, 'image', 'shot.png', 10, 1);
                 INSERT INTO upload (id, capture_id, dest_id, state, updated_at) VALUES (9, 7, 'sftp', 'done', 2);",
            )
            .expect("seed history");
        let mut migrations = MIGRATIONS.to_vec();
        migrations.push("ALTER TABLE upload ADD COLUMN extra INTEGER; DROP TABLE capture; SELECT * FROM missing_table;");

        assert!(migrate_with(&mut connection, &migrations).is_err());

        assert_eq!(
            schema_version(&connection).expect("version"),
            CURRENT_VERSION
        );
        let foreign_keys: i64 = connection
            .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
            .expect("foreign keys");
        assert_eq!(foreign_keys, 1);
        let rows: (i64, i64) = connection
            .query_row(
                "SELECT (SELECT count(*) FROM capture), (SELECT count(*) FROM upload)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("rows");
        assert_eq!(rows, (1, 1));
        let extra: i64 = connection
            .query_row(
                "SELECT count(*) FROM pragma_table_info('upload') WHERE name = 'extra'",
                [],
                |row| row.get(0),
            )
            .expect("columns");
        assert_eq!(extra, 0);
        let backup = Connection::open_with_flags(
            path.with_extension("db.bak"),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .expect("backup");
        assert_eq!(
            schema_version(&backup).expect("backup version"),
            CURRENT_VERSION
        );
    }

    #[test]
    fn a_migration_that_orphans_uploads_is_refused() {
        let (_directory, path) = database();
        let mut connection = open_write(&path).expect("open");
        connection
            .execute_batch(
                "INSERT INTO capture (id, kind, path, bytes, created_at) VALUES (7, 'image', 'shot.png', 10, 1);
                 INSERT INTO upload (id, capture_id, dest_id, state, updated_at) VALUES (9, 7, 'sftp', 'done', 2);",
            )
            .expect("seed history");
        let mut migrations = MIGRATIONS.to_vec();
        migrations.push("DELETE FROM capture;");

        assert!(matches!(
            migrate_with(&mut connection, &migrations),
            Err(HistoryError::ForeignKeys)
        ));
        let captures: i64 = connection
            .query_row("SELECT count(*) FROM capture", [], |row| row.get(0))
            .expect("captures");
        assert_eq!(captures, 1);
    }

    #[test]
    fn a_read_only_connection_opens_a_current_database() {
        let (_directory, path) = database();
        let connection = open_write(&path).expect("open");
        drop(connection);
        let read = open_read(&path).expect("read only open");
        assert_eq!(schema_version(&read).expect("version"), CURRENT_VERSION);
    }

    #[test]
    fn a_read_only_connection_refuses_a_stale_database() {
        let (_directory, path) = database();
        let connection = Connection::open(&path).expect("open");
        connection
            .execute_batch("CREATE TABLE marker (id INTEGER PRIMARY KEY)")
            .expect("create marker");
        drop(connection);
        assert!(matches!(
            open_read(&path),
            Err(HistoryError::StaleSchema { found: 0, .. })
        ));
    }

    #[test]
    fn migrating_twice_is_a_no_op() {
        let (_directory, path) = database();
        let mut connection = open_write(&path).expect("open");
        migrate(&mut connection).expect("second migration");
        assert_eq!(
            schema_version(&connection).expect("version"),
            CURRENT_VERSION
        );
    }
}
