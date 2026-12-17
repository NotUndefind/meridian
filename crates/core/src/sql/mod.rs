pub mod build;
pub mod dialect;

pub use build::{count_rows, qualified_table, select_page, Built};
pub use dialect::{Dialect, MySql, Postgres, Sqlite};
