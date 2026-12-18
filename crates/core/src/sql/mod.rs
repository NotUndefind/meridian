pub mod build;
pub mod dialect;

pub use build::{
    count_rows, like_pattern, qualified_table, select_page, select_page_projected, Built, Param,
    Projection,
};
pub use dialect::{Dialect, MySql, Postgres, Sqlite};
