//! Application Tauri de Meridian.

mod commands;
mod state;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(target_os = "macos")]
    let builder = builder.menu(macos_menu);
    builder
        .plugin(tauri_plugin_dialog::init())
        .manage(state::AppState::load(meridian_core::store::data_dir()))
        .invoke_handler(tauri::generate_handler![
            commands::list_connections,
            commands::save_connection,
            commands::delete_connection,
            commands::test_connection,
            commands::trust_ssh_host,
            commands::parse_connection_url,
            commands::connection_url,
            commands::list_groups,
            commands::get_settings,
            commands::save_settings,
            commands::save_group,
            commands::delete_group,
            commands::connect,
            commands::disconnect,
            commands::list_databases,
            commands::list_objects,
            commands::get_page,
            commands::count_rows,
            commands::primary_key,
            commands::apply_changes,
            commands::split_sql,
            commands::run_statement,
            commands::cancel_query,
            commands::close_query_channel,
            commands::get_structure,
            commands::function_ddl,
            commands::export_data,
            commands::cancel_export,
        ])
        .run(tauri::generate_context!())
        .expect("erreur au lancement de Meridian");
}

/// Menu macOS minimal : celui de Tauri par défaut lie ⌘W à « Fermer la fenêtre », ce qui empêcherait
/// la page de recevoir ⌘W (fermeture de l'onglet actif). Les raccourcis d'édition restent disponibles.
#[cfg(target_os = "macos")]
fn macos_menu<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> tauri::Result<tauri::menu::Menu<R>> {
    use tauri::menu::{Menu, PredefinedMenuItem as Item, Submenu};

    let app_menu = Submenu::with_items(
        app,
        &app.package_info().name,
        true,
        &[
            &Item::about(app, None, None)?,
            &Item::separator(app)?,
            &Item::hide(app, None)?,
            &Item::hide_others(app, None)?,
            &Item::show_all(app, None)?,
            &Item::separator(app)?,
            &Item::quit(app, None)?,
        ],
    )?;
    let edit = Submenu::with_items(
        app,
        "Édition",
        true,
        &[
            &Item::undo(app, None)?,
            &Item::redo(app, None)?,
            &Item::separator(app)?,
            &Item::cut(app, None)?,
            &Item::copy(app, None)?,
            &Item::paste(app, None)?,
            &Item::select_all(app, None)?,
        ],
    )?;
    let window = Submenu::with_items(app, "Fenêtre", true, &[&Item::minimize(app, None)?])?;
    Menu::with_items(app, &[&app_menu, &edit, &window])
}
