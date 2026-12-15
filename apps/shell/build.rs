fn main() {
    // The app's own commands are declared, so each needs a permission a capability grants
    // (capabilities/): no window can call one it was not given.
    let attributes = tauri_build::Attributes::new()
        .app_manifest(tauri_build::AppManifest::new().commands(&["eo_invoke", "eo_chrome"]));
    if let Err(error) = tauri_build::try_build(attributes) {
        eprintln!("tauri-build: {error:#}");
        std::process::exit(1);
    }
}
