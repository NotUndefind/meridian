pub mod build;
pub mod dialect;

pub use build::{
    build_change, count_rows, key_text, like_pattern, qualified_table, select_page,
    select_page_projected, Built, Param, Projection,
};
pub use dialect::{Dialect, MySql, Postgres, Sqlite};
