mod audio;
mod core;
mod demo;
mod extract;
mod i18n;
mod media_keys;
mod private_fs;
mod session;
mod shell;
mod trace;
mod ui;
mod update;
mod ytm;

/// The name people see: menu bar tooltip, sign-in screen, Finder, Keychain prompts.
pub const APP_NAME: &str = "Дзиґа";

fn main() -> eframe::Result {
    // Cookie files an earlier run left behind (killed, crashed, logged out).
    session::remove_cookie_files();
    session::forget_pasted();
    // Started from App Translocation and then moved: quit before macOS takes the code away.
    shell::relocation::watch();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([360.0, 600.0])
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_taskbar(false)
            .with_window_level(egui::WindowLevel::AlwaysOnTop)
            // Keeps the bundle's own icon: otherwise eframe sets egui's, a 4 MB image never seen
            // since the app has no Dock icon.
            .with_icon(egui::IconData::default()),
        event_loop_builder: Some(Box::new(|builder| {
            use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
            builder.with_activation_policy(ActivationPolicy::Accessory);
        })),
        ..Default::default()
    };
    eframe::run_native(
        "ytmusic-tray",
        options,
        Box::new(|cc| Ok(Box::new(ui::PanelApp::new(cc)?))),
    )?;
    shell::quit()
}
