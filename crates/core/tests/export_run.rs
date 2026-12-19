//! `run_export` de bout en bout sur SQLite (sans Docker).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use meridian_core::driver::sqlite::SqliteDriver;
use meridian_core::driver::{Driver, EXPORT_BATCH_ROWS, EXPORT_CHANNEL_CAPACITY};
use meridian_core::error::CoreError;
use meridian_core::export::{run_export, ExportFormat, ExportOptions};
use meridian_core::model::{ExportBatch, ExportSource, QueryChannel, Sort, TableRef};
use tempfile::TempDir;

/// Base temporaire avec une table `ex` de `rows` lignes.
fn fixture(rows: u32) -> (TempDir, Arc<dyn Driver>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("export.db");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(&format!(
        "CREATE TABLE ex(id INTEGER PRIMARY KEY, t TEXT, b BLOB, f REAL);
         WITH RECURSIVE c(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM c WHERE i < {rows})
         INSERT INTO ex SELECT i,
                CASE WHEN i % 7 = 0 THEN NULL ELSE 'ligne, n° ' || i END,
                CASE WHEN i % 3 = 0 THEN x'00ff' ELSE NULL END,
                i * 0.5
         FROM c;"
    ))
    .unwrap();
    drop(conn);
    let drv: Arc<dyn Driver> = Arc::new(SqliteDriver::open(&path).unwrap());
    (dir, drv)
}

fn ch(id: &str) -> QueryChannel {
    QueryChannel {
        id: id.into(),
        database: None,
    }
}

fn table_src() -> ExportSource {
    ExportSource::Table {
        table: TableRef {
            database: None,
            schema: Some("main".into()),
            name: "ex".into(),
        },
        sort: vec![Sort {
            column: "id".into(),
            descending: false,
        }],
        filters: vec![],
    }
}

fn csv() -> ExportOptions {
    ExportOptions {
        format: ExportFormat::Csv,
        bom: false,
    }
}

fn part_of(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap().to_os_string();
    name.push(".part");
    path.with_file_name(name)
}

/// Aucun fichier ne reste dans `dir` à part la base.
fn only_database_left(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with("export.db"))
        .collect()
}

#[tokio::test]
async fn run_export_writes_csv_and_renames() {
    let (dir, drv) = fixture(1203);
    let out = dir.path().join("out.csv");
    let n = run_export(drv, ch("e"), table_src(), csv(), out.clone(), |_| {})
        .await
        .unwrap();
    assert_eq!(n, 1203);
    assert!(!part_of(&out).exists());
    let text = std::fs::read_to_string(&out).unwrap();
    assert_eq!(text.matches("\r\n").count(), 1 + 1203);
    assert!(text.starts_with("id,t,b,f\r\n1,\"ligne, n° 1\",,0.5\r\n"));
    assert!(text.contains("\r\n3,\"ligne, n° 3\",0x00ff,1.5\r\n"));
}

#[tokio::test]
async fn run_export_json_parses() {
    let (dir, drv) = fixture(1203);
    let out = dir.path().join("out.json");
    let opts = ExportOptions {
        format: ExportFormat::Json,
        bom: false,
    };
    run_export(drv, ch("e"), table_src(), opts, out.clone(), |_| {})
        .await
        .unwrap();
    let parsed: serde_json::Value =
        serde_json::from_reader(std::fs::File::open(&out).unwrap()).unwrap();
    let items = parsed.as_array().unwrap();
    assert_eq!(items.len(), 1203);
    assert_eq!(items[6]["t"], serde_json::Value::Null);
    assert_eq!(items[2]["b"], serde_json::json!("0x00ff"));
}

#[tokio::test]
async fn run_export_progress_reports_total() {
    let (dir, drv) = fixture(25_000);
    let out = dir.path().join("out.csv");
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    run_export(drv, ch("e"), table_src(), csv(), out, move |n| {
        log.lock().unwrap().push(n)
    })
    .await
    .unwrap();
    assert_eq!(*seen.lock().unwrap(), vec![10_000, 20_000, 25_000]);
}

#[tokio::test]
async fn run_export_progress_reports_small_total() {
    let (dir, drv) = fixture(1203);
    let out = dir.path().join("out.csv");
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    run_export(drv, ch("e"), table_src(), csv(), out, move |n| {
        log.lock().unwrap().push(n)
    })
    .await
    .unwrap();
    assert_eq!(seen.lock().unwrap().last(), Some(&1203));
}

/// Lance un export de 200 000 lignes et appelle `stop` au premier `progress`.
async fn export_stopped_at_first_progress<F, Fut>(stop: F) -> (TempDir, PathBuf, CoreError)
where
    F: FnOnce(Arc<dyn Driver>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send,
{
    let (dir, drv) = fixture(200_000);
    let out = dir.path().join("big.csv");
    let (signal, mut first) = tokio::sync::mpsc::unbounded_channel::<u64>();
    let stopper = tokio::spawn({
        let drv = Arc::clone(&drv);
        async move {
            if first.recv().await.is_some() {
                stop(drv).await;
            }
        }
    });
    let err = run_export(drv, ch("big"), table_src(), csv(), out.clone(), move |n| {
        let _ = signal.send(n);
    })
    .await
    .unwrap_err();
    stopper.await.unwrap();
    (dir, out, err)
}

#[tokio::test]
async fn run_export_cancel_removes_part_file() {
    let (dir, out, err) =
        export_stopped_at_first_progress(|drv| async move { drv.cancel("big").await.unwrap() })
            .await;
    assert_eq!(err, CoreError::Cancelled);
    assert!(!out.exists());
    assert!(!part_of(&out).exists());
    assert!(only_database_left(dir.path()).is_empty());
}

#[tokio::test]
async fn run_export_close_all_channels_stops_export() {
    let (dir, out, err) =
        export_stopped_at_first_progress(|drv| async move { drv.close_all_channels().await }).await;
    assert!(
        matches!(err, CoreError::Cancelled | CoreError::Connection(_)),
        "{err:?}"
    );
    assert!(!out.exists());
    assert!(!part_of(&out).exists());
    assert!(only_database_left(dir.path()).is_empty());
}

#[tokio::test]
async fn run_export_keeps_existing_file_on_error() {
    let (dir, drv) = fixture(10);
    let out = dir.path().join("out.csv");
    std::fs::write(&out, "ancien").unwrap();
    let src = ExportSource::Query {
        database: None,
        sql: "SELECT nope FROM absente".into(),
    };
    let err = run_export(drv, ch("e"), src, csv(), out.clone(), |_| {})
        .await
        .unwrap_err();
    assert!(matches!(err, CoreError::Query(_)), "{err:?}");
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "ancien");
    assert!(!part_of(&out).exists());
}

/// Rend les droits d'écriture au dossier, même si le test échoue.
struct RestoreWritable(PathBuf);

impl Drop for RestoreWritable {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

#[tokio::test]
async fn run_export_unwritable_dir_is_readable_error() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, drv) = fixture(10);
    let locked = dir.path().join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
    let _restore = RestoreWritable(locked.clone());
    let out = locked.join("out.csv");
    let err = run_export(drv, ch("e"), table_src(), csv(), out.clone(), |_| {})
        .await
        .unwrap_err();
    assert!(matches!(err, CoreError::Io(_)), "{err:?}");
    let msg = err.to_string();
    assert!(
        msg.starts_with(&format!("Impossible d'écrire {}", out.display())),
        "{msg}"
    );
    assert_eq!(std::fs::read_dir(&locked).unwrap().count(), 0);
}

#[tokio::test]
async fn run_export_closes_channel() {
    let (dir, drv) = fixture(1203);
    // Une table temporaire n'existe que sur la connexion du canal qui l'a créée.
    drv.run(&ch("e"), "CREATE TEMP TABLE marker(x)", 10)
        .await
        .unwrap();
    let out = dir.path().join("out.csv");
    run_export(
        Arc::clone(&drv),
        ch("e"),
        table_src(),
        csv(),
        out.clone(),
        |_| {},
    )
    .await
    .unwrap();
    drv.cancel("e").await.unwrap();
    let err = drv
        .run(&ch("e"), "SELECT * FROM marker", 10)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("marker"), "{err}");
    drv.close_channel("e").await;
    let n = run_export(drv, ch("e"), table_src(), csv(), out, |_| {})
        .await
        .unwrap();
    assert_eq!(n, 1203);
}

#[tokio::test]
async fn export_backpressure_bounds_batches() {
    let (dir, drv) = fixture(20_000);
    let (tx, mut rx) = tokio::sync::mpsc::channel(EXPORT_CHANNEL_CAPACITY);
    // Sonde qui ne garde pas le canal ouvert : seule la copie confiée au driver compte.
    let probe = tx.downgrade();
    // Lots envoyés avec succès mais pas encore reçus.
    let queued = move || {
        probe
            .upgrade()
            .map_or(0, |s| s.max_capacity() - s.capacity())
    };
    let db = dir.path().join("export.db");
    let (src, channel) = (table_src(), ch("bp"));
    let export = drv.export(&channel, &src, tx);
    let reader = async move {
        let first = rx.recv().await;
        assert!(matches!(first, Some(ExportBatch::Columns(_))));
        // Lecteur à l'arrêt : le driver remplit le canal puis attend.
        tokio::time::sleep(Duration::from_millis(200)).await;
        let full = queued();
        // Le driver est bloqué au milieu de sa lecture (verrou de lecture SQLite
        // toujours tenu) au lieu d'avoir tout chargé en mémoire : écrire échoue.
        let writer = rusqlite::Connection::open(&db).unwrap();
        writer.busy_timeout(Duration::ZERO).unwrap();
        let write_while_paused = writer.execute("INSERT INTO ex(t) VALUES ('x')", []);
        let (mut received, mut max_ahead, mut rows) = (1usize, full, 0usize);
        loop {
            tokio::time::sleep(Duration::from_millis(5)).await;
            max_ahead = max_ahead.max(queued());
            match rx.recv().await {
                None => break,
                Some(batch) => {
                    received += 1;
                    if let ExportBatch::Rows(r) = batch {
                        assert!(r.len() <= EXPORT_BATCH_ROWS);
                        rows += r.len();
                    }
                }
            }
        }
        (received, max_ahead, rows, full, write_while_paused, writer)
    };
    let (res, (received, max_ahead, rows, full, write_while_paused, writer)) =
        tokio::join!(export, reader);
    assert_eq!(res.unwrap(), 20_000);
    assert_eq!(rows, 20_000);
    assert_eq!(received, 1 + 20_000 / EXPORT_BATCH_ROWS);
    assert_eq!(
        full, EXPORT_CHANNEL_CAPACITY,
        "le canal aurait dû se remplir"
    );
    assert!(
        max_ahead <= EXPORT_CHANNEL_CAPACITY + 1,
        "le driver a pris {max_ahead} lots d'avance"
    );
    let busy = write_while_paused.expect_err("la lecture aurait dû être en cours");
    assert_eq!(
        busy.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseBusy),
        "{busy}"
    );
    // L'export fini, le verrou est rendu.
    writer
        .execute("INSERT INTO ex(t) VALUES ('x')", [])
        .unwrap();
}
