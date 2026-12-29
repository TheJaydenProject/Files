use tauri_specta::{ErrorHandlingMode, collect_commands, collect_events};

use crate::commands::{
    admin, app, archive, clipboard, dragdrop, explorer, git, held, index, instance, keys, layout,
    links, listing, ops, places, preview, properties, search, settings, shell_menu, sizes, tray,
    tree, viewer, window,
};

/// Every command and event the UI may use; `bindings.ts` is generated from this list.
pub fn specta_builder() -> tauri_specta::Builder<tauri::Wry> {
    tauri_specta::Builder::<tauri::Wry>::new()
        .commands(collect_commands![
            settings::settings_get,
            settings::settings_set,
            app::app_exit,
            app::app_home,
            layout::layout_get,
            layout::layout_save,
            listing::listing_open,
            listing::listing_close,
            listing::listing_window,
            listing::listing_set_sort,
            listing::listing_set_group,
            listing::listing_set_filter,
            listing::listing_select,
            listing::listing_refresh,
            listing::entry_open,
            listing::entry_place,
            listing::pane_back,
            listing::pane_forward,
            listing::pane_up,
            window::window_is_maximized,
            window::window_minimize,
            window::window_toggle_maximize,
            window::window_close,
            window::window_start_drag,
            window::window_show_menu,
            window::window_place_max_button,
            window::window_new_with_tab,
            tree::drives_list,
            tree::tree_children,
            git::git_badges,
            tree::drive_get,
            settings::folders_toggle_hidden,
            settings::favourites_add,
            settings::favourites_remove,
            places::recents_visit,
            places::recents_list,
            places::palette_commands_get,
            places::palette_commands_save,
            keys::settings_set_key,
            ops::ops_start,
            ops::ops_answer,
            ops::ops_pause,
            ops::ops_resume,
            ops::ops_cancel,
            ops::ops_new_folder,
            ops::ops_new_file,
            ops::ops_rename,
            ops::shellnew_list,
            ops::ops_undo,
            ops::ops_bin_refusal,
            ops::ops_describe,
            ops::jobs_finished,
            ops::jobs_running,
            ops::partials_left,
            ops::partials_delete,
            app::app_quit_anyway,
            clipboard::clipboard_copy,
            clipboard::clipboard_copy_paths,
            clipboard::clipboard_copy_picture,
            clipboard::clipboard_paste,
            clipboard::clipboard_holds,
            dragdrop::drop_zones_set,
            dragdrop::drag_start,
            dragdrop::ops_shortcuts,
            properties::properties_get,
            properties::properties_windows,
            properties::ops_open_with,
            shell_menu::shell_menu_show,
            shell_menu::shell_pinned_run,
            held::held_what,
            index::checksums_read,
            index::checksums_copy,
            index::duplicates_find,
            index::duplicates_found,
            preview::preview_open,
            viewer::viewer_open,
            viewer::viewer_first,
            viewer::viewer_folder,
            viewer::viewer_picture,
            viewer::viewer_showing,
            viewer::marks_toggle,
            viewer::marks_list,
            viewer::viewer_default_app,
            viewer::viewer_set_default_app,
            window::window_toggle_full_screen,
            listing::listing_row_of_name,
            sizes::sizes_calculate,
            sizes::sizes_stop,
            sizes::sizes_quiet,
            search::search_start,
            archive::archive_password_set,
            search::search_stop,
            search::search_start_everything,
            crate::commands::rename::rename_sources,
            crate::commands::rename::rename_preview,
            crate::commands::rename::rename_run,
            sizes::sizes_note,
            sizes::usage_open,
            sizes::usage_view,
            sizes::usage_at,
            sizes::usage_locate,
            sizes::usage_close,
            admin::admin_status,
            admin::admin_toggle,
            admin::admin_run_as,
            instance::instance_switch,
            instance::instance_keep,
            explorer::takeover_status,
            explorer::takeover_set,
            explorer::explorer_restart,
            links::link_pending,
            links::links_registered,
            links::links_register,
            crate::updates::update_restart,
            crate::diagnostics::diagnostics_info,
            crate::diagnostics::diagnostics_copy,
            crate::diagnostics::diagnostics_window_painted,
            crate::diagnostics::diagnostics_crashed_last_time,
        ])
        .events(collect_events![
            settings::SettingsChanged,
            window::WindowStateChanged,
            window::WindowButtonState,
            dragdrop::DragOverWindow,
            admin::AdminChanged,
            ops::JobChanged,
            app::QuitAsked,
            instance::StaleCopy,
            tray::HelperRestarted,
            links::LinkWaiting,
            viewer::ViewerShowing,
            git::GitChanged,
            crate::updates::UpdateNotice
        ])
        // Part II's column table, so the UI's headers and menus and Rust's cells share it.
        .constant("COLUMNS", files_vfs::COLUMNS)
        // Commands resolve to { status: "ok", data } or { status: "error", error: IpcError },
        // so the UI sees typed errors (DESIGN 7.2) instead of a thrown unknown.
        .error_handling(ErrorHandlingMode::Result)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes `apps/desktop/src/bindings.ts`; CI fails when the committed copy differs.
    #[test]
    fn export_bindings() {
        specta_builder()
            .export(
                specta_typescript::Typescript::default()
                    .header("// Generated by tauri-specta. Do not edit.\n"),
                "../src/bindings.ts",
            )
            .expect("bindings export");
    }
}
