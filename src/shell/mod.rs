//! The app's presence on macOS: menu bar icon, its menu, the panel window and tool checks.

mod drag;
pub mod panel;
pub mod relocation;
pub mod tools;
mod usage;

use std::cell::RefCell;

use objc2_app_kit::{NSAccessibility, NSEvent, NSEventModifierFlags, NSImage, NSImageSymbolConfiguration};
use objc2_foundation::NSString;
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::core::Command;

thread_local! {
    /// The menu bar icon, on the main thread, where the panel and the tray reach it.
    static ICON: RefCell<Option<TrayIcon>> = const { RefCell::new(None) };
    /// The menu's processor and memory lines, and when the app started, for the averages.
    static USAGE: RefCell<Option<(MenuItem, MenuItem, std::time::Instant)>> = const { RefCell::new(None) };
}

/// What the menu bar icon shows.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct TrayState {
    pub playing: bool,
    /// Title and artists of the current track.
    pub track: Option<(String, String)>,
}

impl TrayState {
    /// The tooltip, also read out by VoiceOver.
    pub fn describe(&self) -> String {
        match (&self.track, self.playing) {
            (Some((title, artists)), true) => crate::i18n::trf!("{}: грає «{title}», {artists}", "{}: playing “{title}”, {artists}", crate::APP_NAME),
            (Some((title, artists)), false) => crate::i18n::trf!("{}: пауза, «{title}», {artists}", "{}: paused, “{title}”, {artists}", crate::APP_NAME),
            (None, _) => crate::APP_NAME.to_string(),
        }
    }
}

pub struct Tray {
    shown: TrayState,
    play_pause: MenuItem,
    menu: Menu,
    /// "Update to X.Y.Z…", in the menu only while an update is offered.
    update: MenuItem,
    update_shown: Option<crate::update::Version>,
}

impl Tray {
    /// Must be called once the event loop runs (from the eframe app creator). A click opens the
    /// panel; a right click (or Control-click) opens the menu: the version, an offered update, what
    /// the app uses, Play or Pause,
    /// Choose another browser, Quit.
    pub fn create(
        ctx: egui::Context,
        commands: tokio::sync::mpsc::UnboundedSender<Command>,
        updater: crate::update::Updater,
    ) -> Result<Self, String> {
        let play_pause = MenuItem::new(play_pause_label(false), true, None);
        let change_browser = MenuItem::new(crate::i18n::t("Вибрати інший браузер", "Choose another browser"), true, None);
        let quit = MenuItem::new(crate::i18n::t("Вийти", "Quit"), true, None);
        let update = MenuItem::new("", true, None);
        let version = MenuItem::new(format!("{} {}", crate::APP_NAME, env!("CARGO_PKG_VERSION")), false, None);
        let cpu = MenuItem::new("", false, None);
        let memory = MenuItem::new("", false, None);
        let menu = Menu::new();
        menu.append_items(&[&version, &cpu, &memory, &PredefinedMenuItem::separator(), &play_pause, &change_browser, &quit]).map_err(|e| e.to_string())?;
        USAGE.with(|slot| *slot.borrow_mut() = Some((cpu, memory, std::time::Instant::now())));
        show_usage();

        let icon = TrayIconBuilder::new()
            .with_icon_templated(menu_bar_icon(false, false))
            .with_tooltip(crate::APP_NAME)
            .with_menu(Box::new(menu.clone()))
            .with_menu_on_left_click(false)
            .with_menu_on_right_click(true)
            .build()
            .map_err(|e| e.to_string())?;
        ICON.with(|slot| *slot.borrow_mut() = Some(icon));

        let click_ctx = ctx.clone();
        TrayIconEvent::set_event_handler(Some(move |event| {
            let TrayIconEvent::Click { button, button_state, .. } = event else { return };
            let menu_click = button == MouseButton::Right || NSEvent::modifierFlags_class().contains(NSEventModifierFlags::Control);
            if button_state == MouseButtonState::Down {
                // Comes just before tray-icon shows the menu on the same press.
                if menu_click {
                    show_usage();
                }
                return;
            }
            // tray-icon highlights the icon on a press and clears it only when a menu closes.
            unhighlight();
            if button != MouseButton::Left || menu_click {
                return;
            }
            panel::toggle();
            click_ctx.request_repaint();
        }));

        let ids = MenuIds {
            play_pause: play_pause.id().clone(),
            change_browser: change_browser.id().clone(),
            quit: quit.id().clone(),
            update: update.id().clone(),
        };
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
            if event.id == ids.quit {
                self::quit();
            } else if event.id == ids.play_pause {
                let _ = commands.send(Command::TogglePlayPause);
                ctx.request_repaint();
            } else if event.id == ids.change_browser {
                let _ = commands.send(Command::SignOut);
                ctx.request_repaint();
            } else if event.id == ids.update {
                // The panel shows how the update goes, or why it failed.
                updater.install();
                panel::show();
                ctx.request_repaint();
            }
        })));

        let tray = Self { shown: TrayState::default(), play_pause, menu, update, update_shown: None };
        tray.describe_icon();
        tray.set_state_icon(false, false);
        Ok(tray)
    }

    /// Adds "Download version X.Y.Z" under the version line while `offered` is set, and takes it
    /// away after.
    pub fn show_update(&mut self, offered: Option<crate::update::Version>) {
        if offered == self.update_shown {
            return;
        }
        if self.update_shown.is_some() {
            let _ = self.menu.remove(&self.update);
        }
        if let Some(version) = offered {
            self.update.set_text(crate::i18n::trf!("Завантажити версію {version}", "Download version {version}"));
            let _ = self.menu.insert(&self.update, 1);
        }
        self.update_shown = offered;
        self.set_state_icon(self.shown.playing, offered.is_some());
        self.describe_icon();
    }

    pub fn status_item(&self) -> Option<objc2::rc::Retained<objc2_app_kit::NSStatusItem>> {
        ICON.with(|slot| slot.borrow().as_ref().and_then(|icon| icon.ns_status_item()))
    }

    /// Shows whether music plays: the pause symbol while it plays, the play symbol otherwise. The icon is
    /// still: macOS redraws every copy of a menu bar item on each change, so an animated icon would
    /// cost a tenth of a core for as long as music plays.
    pub fn show(&mut self, state: TrayState) {
        if state == self.shown {
            return;
        }
        if state.playing != self.shown.playing {
            self.set_state_icon(state.playing, self.update_shown.is_some());
            self.play_pause.set_text(play_pause_label(state.playing));
        }
        self.shown = state;
        self.describe_icon();
    }

    /// The tooltip and the VoiceOver label: the playback state, and an offered update.
    fn describe_icon(&self) {
        let mut text = self.shown.describe();
        if let Some(version) = self.update_shown {
            text.push_str(&crate::i18n::trf!(". Доступна версія {version}", ". Version {version} is available"));
        }
        ICON.with(|slot| {
            if let Some(icon) = slot.borrow().as_ref() {
                let _ = icon.set_tooltip(Some(text.clone()));
            }
        });
        self.label_for_voiceover(&text);
    }

    /// The play or pause symbol; an arrow up in a filled circle while an update waits, which the
    /// tooltip explains.
    fn set_state_icon(&self, playing: bool, update: bool) {
        let name = match (update, playing) {
            (true, _) => "arrow.up.circle.fill",
            (false, true) => "pause.circle",
            (false, false) => "play.circle",
        };
        if let Some(image) = symbol(name) {
            if self.set_image(&image) {
                return;
            }
        }
        ICON.with(|slot| {
            if let Some(icon) = slot.borrow().as_ref() {
                let _ = icon.set_icon_templated(Some(menu_bar_icon(playing, update)));
            }
        });
    }

    fn set_image(&self, image: &NSImage) -> bool {
        let Some(item) = self.status_item() else { return false };
        let Some(mtm) = objc2::MainThreadMarker::new() else { return false };
        let Some(button) = item.button(mtm) else { return false };
        button.setImage(Some(image));
        true
    }

    fn label_for_voiceover(&self, text: &str) {
        let Some(item) = self.status_item() else { return };
        let Some(mtm) = objc2::MainThreadMarker::new() else { return };
        if let Some(button) = item.button(mtm) {
            button.setAccessibilityLabel(Some(&NSString::from_str(text)));
        }
    }
}

/// A system SF Symbol sized for the menu bar, as a template image, drawn by macOS (nothing is
/// bundled).
fn symbol(name: &str) -> Option<objc2::rc::Retained<NSImage>> {
    let symbol = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None)?;
    let config = NSImageSymbolConfiguration::configurationWithPointSize_weight(15.0, 0.0);
    let image = symbol.imageWithSymbolConfiguration(&config).unwrap_or(symbol);
    image.setTemplate(true);
    Some(image)
}

fn unhighlight() {
    let Some(mtm) = objc2::MainThreadMarker::new() else { return };
    ICON.with(|slot| {
        if let Some(button) = slot.borrow().as_ref().and_then(|icon| icon.ns_status_item()).and_then(|item| item.button(mtm)) {
            button.highlight(false);
        }
    });
}

struct MenuIds {
    play_pause: MenuId,
    change_browser: MenuId,
    quit: MenuId,
    update: MenuId,
}

/// Refreshes the menu's processor and memory lines; measured only when the menu opens.
fn show_usage() {
    USAGE.with(|slot| {
        let Some((cpu, memory, started)) = slot.borrow().as_ref().map(|(c, m, s)| (c.clone(), m.clone(), *s)) else { return };
        let Some(measured) = usage::measure(started) else { return };
        let (cpu_text, memory_text) = usage::describe(&measured);
        cpu.set_text(cpu_text);
        memory.set_text(memory_text);
    });
}

/// What the menu item does on the next choice: pause while music plays, play otherwise.
fn play_pause_label(playing: bool) -> &'static str {
    if playing { crate::i18n::t("Пауза", "Pause") } else { crate::i18n::t("Відтворити", "Play") }
}

/// A 36×36 (18 pt @2x) template image, the fallback for the system symbols. Only alpha matters for
/// a template image; macOS tints it for light and dark menu bars. A ring with two pause bars while
/// music plays, a ring with a play triangle otherwise.
fn menu_bar_icon(playing: bool, update: bool) -> Icon {
    const SIZE: u32 = 36;
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    let c = (SIZE as f32 - 1.0) / 2.0;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (fx, fy) = (x as f32 - c, y as f32 - c);
            let alpha = if update {
                update_alpha(fx, fy)
            } else if playing {
                pause_alpha(fx, fy)
            } else {
                play_alpha(fx, fy)
            };
            rgba[((y * SIZE + x) * 4 + 3) as usize] = alpha;
        }
    }
    Icon::from_rgba(rgba, SIZE, SIZE).expect("valid icon")
}

/// A filled disc with an arrow pointing up cut out of it.
fn update_alpha(fx: f32, fy: f32) -> u8 {
    let disc = (fx * fx + fy * fy).sqrt() <= 16.5;
    let shaft = fx.abs() <= 2.0 && (-2.0..=9.0).contains(&fy);
    let head = (-10.0..=-1.0).contains(&fy) && fx.abs() <= (fy + 10.0) * 0.85;
    if disc && !shaft && !head { 255 } else { 0 }
}

fn pause_alpha(fx: f32, fy: f32) -> u8 {
    let r = (fx * fx + fy * fy).sqrt();
    let ring = (13.0..=16.5).contains(&r);
    let bars = fy.abs() <= 6.5 && ((-5.5..=-1.5).contains(&fx) || (1.5..=5.5).contains(&fx));
    if ring || bars { 255 } else { 0 }
}

fn play_alpha(fx: f32, fy: f32) -> u8 {
    let r = (fx * fx + fy * fy).sqrt();
    let ring = (13.0..=16.5).contains(&r);
    // Triangle pointing right: x from -5 to 7, half-height shrinking towards the tip.
    let triangle = (-5.0..=7.0).contains(&fx) && fy.abs() <= (7.0 - fx) * 0.58;
    if ring || triangle { 255 } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::TrayState;

    #[test]
    fn tooltip_says_whether_music_plays() {
        let track = Some(("Sonne".to_string(), "Grandma's Smuzi".to_string()));
        assert_eq!(TrayState { playing: true, track: track.clone() }.describe(), "Дзиґа: грає «Sonne», Grandma's Smuzi");
        assert_eq!(TrayState { playing: false, track }.describe(), "Дзиґа: пауза, «Sonne», Grandma's Smuzi");
        assert_eq!(TrayState::default().describe(), "Дзиґа");
    }
}

/// Stops yt-dlp runs and deletes cookie files before exiting: `exit` itself runs no destructors.
pub fn quit() -> ! {
    crate::extract::stop_all();
    crate::session::remove_cookie_files();
    std::process::exit(0);
}
