use nier::db;
use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};
use std::borrow::Cow;
use std::path::Path;

async fn open(path: &Path) -> SqlitePool {
    SqlitePoolOptions::new().max_connections(1).connect_with(SqliteConnectOptions::new().filename(path).create_if_missing(true).foreign_keys(true)).await.unwrap()
}

async fn count(pool: &SqlitePool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

async fn tracking_tables(pool: &SqlitePool) -> Vec<String> {
    sqlx::query_scalar("SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE '%migrations' ORDER BY name").fetch_all(pool).await.unwrap()
}

#[tokio::test]
async fn a_new_database_records_the_migrations_of_this_build_and_no_other_list() {
    let dir = tempfile::tempdir().unwrap();
    let pool = db::connect(&dir.path().join("n.db")).await.unwrap();
    assert_eq!(tracking_tables(&pool).await, ["_sqlx_migrations"]);
    assert_eq!(db::applied_migration(&pool).await.unwrap(), db::known_migration());
}

#[tokio::test]
async fn a_converted_database_starts_and_keeps_its_rows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    let pool = open(&path).await;
    // A database converted for personal use records the migrations up to the marker, 49.
    let set = sqlx::migrate!("./migrations");
    let converted = Migrator { migrations: Cow::Owned(set.iter().filter(|m| m.version <= 49).cloned().collect()), ..set };
    converted.run(&pool).await.unwrap();
    for insert in [
        "INSERT INTO topics (id, name, kind, state, folder, created, updated) VALUES (1, 'alpha', 'task', 'active', '/t/1', 1, 1)",
        "INSERT INTO threads (id, topic_id, title, state, depth, created) VALUES (1, 1, 'alpha', 'active', 0, 1)",
        "INSERT INTO items (id, kind, text, short, topic_id, thread_id, state, closed_line, closed_by, created, updated, lane, ext_id) VALUES (1, 'later', 'card', 'card', 1, 1, 'closed', 'closed by the conversion', 'nier', 1, 1, 'soon', 'm1')",
        "INSERT INTO ccflare_costs (kind, conversation, part, window_start, account_pct, eur, models, version, fetched_at) VALUES ('day', 'c1', '2026-12-28', 7, 1.5, 2.5, 'opus', 3.0, 8)",
    ] {
        sqlx::query(insert).execute(&pool).await.unwrap();
    }
    pool.close().await;

    let pool = db::connect(&path).await.unwrap();
    assert_eq!(tracking_tables(&pool).await, ["_sqlx_migrations"]);
    let item = nier::db::items::get(&pool, 1).await.unwrap().unwrap();
    assert_eq!((item.text.as_str(), item.state.as_str(), item.closed_line.as_deref()), ("card", "closed", Some("closed by the conversion")));
    let kept: (String, String) = sqlx::query_as("SELECT lane, ext_id FROM items").fetch_one(&pool).await.unwrap();
    assert_eq!(kept, ("soon".to_string(), "m1".to_string()));
    let cost: (String, String, String, i64, f64, f64, String, f64, i64) =
        sqlx::query_as("SELECT kind, conversation, part, window_start, account_pct, eur, models, version, fetched_at FROM ccflare_costs").fetch_one(&pool).await.unwrap();
    assert_eq!(cost, ("day".into(), "c1".into(), "2026-12-28".into(), 7, 1.5, 2.5, "opus".into(), 3.0, 8));
}

#[tokio::test]
async fn a_database_that_was_not_converted_refuses_to_start_and_keeps_its_rows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("n.db");
    let pool = db::connect(&path).await.unwrap();
    for sql in [
        "INSERT INTO topics (name, kind, state, folder, created, updated) VALUES ('alpha', 'task', 'active', '/t/1', 1, 2)",
        "ALTER TABLE items RENAME COLUMN ext_id TO old_name",
        "UPDATE _sqlx_migrations SET checksum = x'00' WHERE version = 27",
        "DELETE FROM _sqlx_migrations WHERE version >= 49",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    pool.close().await;
    let err = db::connect(&path).await.unwrap_err().to_string();
    assert!(err.contains("27"), "{err}");
    let pool = open(&path).await;
    assert_eq!(count(&pool, "SELECT count(*) FROM topics WHERE name = 'alpha'").await, 1);
    assert_eq!(count(&pool, "SELECT max(version) FROM _sqlx_migrations").await, 48);
    assert_eq!(count(&pool, "SELECT count(*) FROM pragma_table_info('items') WHERE name = 'old_name'").await, 1);
}
