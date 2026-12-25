fn main() {
    // Naming the app's commands makes them subject to capabilities, so only the
    // window granted them can call them (ADR-0016 §3).
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "agent_request",
            "agent_state",
            "agent_pick_folder",
            "agent_pick_import",
            "places_get",
            "places_begin",
            "places_switch",
            "places_add_local",
            "places_add_server",
            "places_remove",
            "books_backup",
            "books_pick_backup",
            "books_restore",
            "books_put_back",
            "books_forget_earlier",
            "books_export",
            "books_remove",
        ]),
    ))
    .expect("tauri build configuration");
}
