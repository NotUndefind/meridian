//! Commandes appelées par l'interface : simples délégations vers `AppState`.

use meridian_core::export::ExportOptions;
use meridian_core::model::{
    Change, ExportSource, Filter, Page, PageQuery, QueryChannel, QueryResult, RowCount,
    SchemaObjects, TableRef, TableStructure,
};
use meridian_core::settings::Settings;
use meridian_core::sql::StatementSpan;
use meridian_core::store::{ConnectionConfig, Engine, Group};
use meridian_core::url::ParsedUrl;
use tauri::{AppHandle, Emitter, State};

use crate::state::{AppState, CommandError};

type Res<T> = Result<T, CommandError>;

#[tauri::command]
pub fn list_connections(state: State<AppState>) -> Vec<ConnectionConfig> {
    state.list_connections()
}

#[tauri::command]
pub fn save_connection(
    state: State<AppState>,
    connection: ConnectionConfig,
    password: Option<String>,
    ssh_secret: Option<String>,
) -> Res<ConnectionConfig> {
    state.save_connection(connection, password, ssh_secret)
}

#[tauri::command]
pub async fn test_connection(
    state: State<'_, AppState>,
    connection: ConnectionConfig,
    password: Option<String>,
    ssh_secret: Option<String>,
) -> Res<()> {
    state
        .test_connection(connection, password, ssh_secret)
        .await
}

#[tauri::command]
pub fn trust_ssh_host(
    state: State<AppState>,
    host: String,
    port: u16,
    public_key: String,
) -> Res<()> {
    state.trust_ssh_host(&host, port, &public_key)
}

#[tauri::command]
pub fn parse_connection_url(state: State<AppState>, url: String) -> Res<ParsedUrl> {
    state.parse_connection_url(&url)
}

#[tauri::command]
pub fn connection_url(state: State<AppState>, id: String, with_password: bool) -> Res<String> {
    state.connection_url(&id, with_password)
}

#[tauri::command]
pub fn delete_connection(state: State<AppState>, id: String) -> Res<()> {
    state.delete_connection(&id)
}

#[tauri::command]
pub fn get_settings(state: State<AppState>) -> Settings {
    state.get_settings()
}

#[tauri::command]
pub fn save_settings(state: State<AppState>, settings: Settings) -> Res<Settings> {
    state.save_settings(settings)
}

#[tauri::command]
pub fn list_groups(state: State<AppState>) -> Vec<Group> {
    state.list_groups()
}

#[tauri::command]
pub fn save_group(state: State<AppState>, group: Group) -> Res<Group> {
    state.save_group(group)
}

#[tauri::command]
pub fn delete_group(state: State<AppState>, id: String) -> Res<()> {
    state.delete_group(&id)
}

#[tauri::command]
pub async fn connect(state: State<'_, AppState>, connection_id: String) -> Res<String> {
    state.connect(&connection_id).await
}

#[tauri::command]
pub async fn disconnect(state: State<'_, AppState>, session_id: String) -> Res<()> {
    state.disconnect(&session_id).await;
    Ok(())
}

#[tauri::command]
pub async fn list_databases(state: State<'_, AppState>, session_id: String) -> Res<Vec<String>> {
    state.list_databases(&session_id).await
}

#[tauri::command]
pub async fn list_objects(
    state: State<'_, AppState>,
    session_id: String,
    database: String,
) -> Res<Vec<SchemaObjects>> {
    state.list_objects(&session_id, &database).await
}

#[tauri::command]
pub async fn get_page(
    state: State<'_, AppState>,
    session_id: String,
    query: PageQuery,
) -> Res<Page> {
    state.get_page(&session_id, query).await
}

#[tauri::command]
pub async fn count_rows(
    state: State<'_, AppState>,
    session_id: String,
    table: TableRef,
    filters: Option<Vec<Filter>>,
) -> Res<RowCount> {
    state
        .count_rows(&session_id, table, filters.unwrap_or_default())
        .await
}

#[tauri::command]
pub async fn primary_key(
    state: State<'_, AppState>,
    session_id: String,
    table: TableRef,
) -> Res<Vec<String>> {
    state.primary_key(&session_id, table).await
}

#[tauri::command]
pub async fn apply_changes(
    state: State<'_, AppState>,
    session_id: String,
    table: TableRef,
    changes: Vec<Change>,
) -> Res<()> {
    state.apply_changes(&session_id, table, changes).await
}

/// Async : exécutée hors du thread principal, un gros script ne fige pas l'interface.
#[tauri::command]
pub async fn split_sql(
    state: State<'_, AppState>,
    engine: Engine,
    sql: String,
) -> Res<Vec<StatementSpan>> {
    Ok(state.split_sql(engine, &sql))
}

#[tauri::command]
pub async fn run_statement(
    state: State<'_, AppState>,
    session_id: String,
    channel: QueryChannel,
    sql: String,
) -> Res<QueryResult> {
    state.run_statement(&session_id, channel, &sql).await
}

#[tauri::command]
pub async fn cancel_query(
    state: State<'_, AppState>,
    session_id: String,
    channel_id: String,
) -> Res<()> {
    state.cancel_query(&session_id, &channel_id).await
}

#[tauri::command]
pub async fn close_query_channel(
    state: State<'_, AppState>,
    session_id: String,
    channel_id: String,
) -> Res<()> {
    state.close_query_channel(&session_id, &channel_id).await;
    Ok(())
}

#[tauri::command]
pub async fn get_structure(
    state: State<'_, AppState>,
    session_id: String,
    table: TableRef,
) -> Res<TableStructure> {
    state.get_structure(&session_id, table).await
}

#[tauri::command]
pub async fn function_ddl(
    state: State<'_, AppState>,
    session_id: String,
    function: TableRef,
    detail: Option<String>,
) -> Res<String> {
    state.function_ddl(&session_id, function, detail).await
}

/// Attend la fin de l'export ; émet `export-progress` { exportId, rows }.
#[tauri::command]
pub async fn export_data(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    export_id: String,
    source: ExportSource,
    options: ExportOptions,
    path: String,
) -> Res<u64> {
    let id = export_id.clone();
    state
        .export_data(
            &session_id,
            &export_id,
            source,
            options,
            path.into(),
            move |rows| {
                let _ = app.emit(
                    "export-progress",
                    serde_json::json!({ "exportId": id, "rows": rows }),
                );
            },
        )
        .await
}

#[tauri::command]
pub async fn cancel_export(
    state: State<'_, AppState>,
    session_id: String,
    export_id: String,
) -> Res<()> {
    state.cancel_export(&session_id, &export_id).await
}
