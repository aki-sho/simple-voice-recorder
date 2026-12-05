fn main() {
    // Rebuild the Windows executable resources when the app icon changes.
    println!("cargo:rerun-if-changed=icons/icon.ico");
    println!("cargo:rerun-if-env-changed=SVR_LICENSE_ARCHIVE");
    println!("cargo:rerun-if-changed=../THIRD_PARTY_NOTICES.md");
    let archive =
        std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("release-licenses.zip");
    if let Some(source) = std::env::var_os("SVR_LICENSE_ARCHIVE") {
        println!(
            "cargo:rerun-if-changed={}",
            std::path::Path::new(&source).display()
        );
        std::fs::copy(source, archive).expect("could not embed the release licenses");
    } else {
        std::fs::write(archive, []).expect("could not initialize the license resource");
    }
    let app_manifest = tauri_build::AppManifest::new().commands(&[
        "get_settings",
        "recover_recording",
        "set_default_format",
        "choose_save_folder",
        "begin_recording",
        "append_recording",
        "seal_recording",
        "save_recording",
        "discard_recording",
        "list_recordings",
        "open_recording",
        "close_recording",
        "delete_recording",
        "close_app",
        "export_legal",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(app_manifest))
        .expect("failed to configure Windows resources and IPC permissions");
}
