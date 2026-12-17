//! Génère une base SQLite de test volumineuse pour éprouver la grille paginée.
//!
//! Usage : `cargo run -p meridian-core --example make_big_sqlite -- <fichier.db> [lignes]`
//! (1 000 000 lignes par défaut). Le fichier existant est remplacé.

use std::time::Instant;

use rusqlite::{params, Connection};

const WORDS: [&str; 8] = [
    "alpha", "bravo", "charlie", "delta", "écho", "foxtrot", "golf", "hôtel",
];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let path = args
        .next()
        .ok_or("usage : make_big_sqlite <fichier.db> [lignes]")?;
    let rows: u64 = match args.next() {
        Some(n) => n.parse()?,
        None => 1_000_000,
    };

    let start = Instant::now();
    let _ = std::fs::remove_file(&path);
    let mut conn = Connection::open(&path)?;
    conn.execute_batch(
        "PRAGMA journal_mode = OFF;
         PRAGMA synchronous = OFF;
         CREATE TABLE items (
             id INTEGER PRIMARY KEY,
             label TEXT NOT NULL,
             amount REAL NOT NULL,
             created_at TIMESTAMP NOT NULL,
             note TEXT
         );",
    )?;

    let tx = conn.transaction()?;
    {
        let mut stmt = tx.prepare(
            "INSERT INTO items (id, label, amount, created_at, note) VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        for i in 0..rows {
            let label = format!("{} {i}", WORDS[(i % WORDS.len() as u64) as usize]);
            let amount = (i * 7919 % 100_000) as f64 / 100.0;
            // Un horodatage par minute à partir du 1er janvier 2026.
            let minutes = i % (365 * 24 * 60);
            let created_at = format!(
                "2026-{:02}-{:02} {:02}:{:02}:00",
                minutes / (31 * 24 * 60) % 12 + 1,
                minutes / (24 * 60) % 28 + 1,
                minutes / 60 % 24,
                minutes % 60
            );
            let note = (i % 3 != 0).then(|| format!("note {}", i % 1000));
            stmt.execute(params![i as i64 + 1, label, amount, created_at, note])?;
        }
    }
    tx.commit()?;

    println!(
        "{rows} lignes écrites dans {path} en {:.2} s",
        start.elapsed().as_secs_f64()
    );
    Ok(())
}
