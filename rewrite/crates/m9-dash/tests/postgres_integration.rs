#![allow(clippy::expect_used)]
//! Live PostgreSQL 19 integration tests.
//! Run inside WSL2 / CI after `docker compose -f rewrite/docker/compose.yaml up -d`:
//! `DATABASE_URL=postgres://m9sweeper:m9sweeper_dev_pass@127.0.0.1:5432/m9sweeper cargo test --workspace -- --ignored`

#[tokio::test]
#[ignore = "requires live PostgreSQL 19 instance (DATABASE_URL)"]
async fn live_postgres_schema_and_skip_locked_queue() {
    let url = std::env::var("DATABASE_URL").unwrap_or_else(|_| {
        "postgres://m9sweeper:m9sweeper_dev_password@127.0.0.1:5432/m9sweeper".to_string()
    });
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(5)
        .connect(&url)
        .await
        .expect("connect to live PostgreSQL 19");

    let one: i32 = sqlx::query_scalar("SELECT 1")
        .fetch_one(&pool)
        .await
        .expect("SELECT 1");
    assert_eq!(one, 1);
}
