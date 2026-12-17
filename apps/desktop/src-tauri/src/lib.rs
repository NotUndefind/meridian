//! Application Tauri de Meridian.

mod commands;
mod state;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(state::AppState::load(meridian_core::store::data_dir()))
        .invoke_handler(tauri::generate_handler![
            commands::list_connections,
            commands::save_connection,
            commands::delete_connection,
            commands::list_groups,
            commands::save_group,
            commands::delete_group,
            commands::connect,
            commands::disconnect,
            commands::list_databases,
            commands::list_objects,
            commands::get_page,
            commands::count_rows,
        ])
        .run(tauri::generate_context!())
        .expect("erreur au lancement de Meridian");
}
