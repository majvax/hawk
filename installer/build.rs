fn main() {
    // The window's frontend and Windows resources only exist with the gui
    // feature; the command-line build needs neither.
    #[cfg(feature = "gui")]
    {
        // Tauri's own manifest names no execution level, and Windows takes a
        // program called "setup" without one for an installer: it then wants an
        // administrator even for `hawk-setup status`. What needs one asks itself.
        println!("cargo:rerun-if-changed=windows-app-manifest.xml");
        let windows = tauri_build::WindowsAttributes::new().app_manifest(include_str!("windows-app-manifest.xml"));
        tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(windows))
            .expect("couldn't prepare the setup window's resources");
    }
}
