pub mod build;
pub mod dialect;
pub mod split;

pub use build::{
    build_change, count_rows, key_text, like_pattern, qualified_table, select_all,
    select_all_projected, select_page, select_page_projected, Built, Param, Projection,
};
pub use dialect::{Dialect, MySql, Postgres, Sqlite};
pub use split::{split_statements, StatementSpan};
