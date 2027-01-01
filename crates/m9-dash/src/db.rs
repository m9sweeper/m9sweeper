//! Minimal PostgreSQL-only facade over `sqlx-core` and `sqlx-postgres`.
//!
//! Eliminates the umbrella `sqlx` crate along with `sqlx-macros`, `sqlx-mysql`, `sqlx-sqlite`,
//! `rsa`, and `libsqlite3-sys` from both compile graphs and `Cargo.lock`.

pub use sqlx_core::{
    error::Error, query::query, query_scalar::query_scalar, raw_sql::raw_sql, row::Row,
};
pub use sqlx_postgres::PgPool;

pub mod postgres {
    pub use sqlx_postgres::{PgPoolOptions, PgRow};
}
