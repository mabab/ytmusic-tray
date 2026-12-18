//! The app's presence on macOS: menu bar icon, its menu, the panel window and tool checks.

mod drag;
pub mod panel;
pub mod relocation;
pub mod tools;

use std::cell::RefCell;

use objc2_app_kit::{NSAccessibility, NSEvent, NSEventModifierFlags, NSImage, NSImageSymbolConfiguration};
use objc2_foundation::NSString;
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::core::Command;

thread_local! {
    /// The menu bar icon, on the main thread: the click handler reaches it to open the menu.
    static ICON: RefCell<Option<TrayIcon>> = const { RefCell::new(None) };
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
}

impl Tray {
    /// Must be called once the event loop runs (from the eframe app creator). A click opens the
    /// panel; a right click (or Control-click) plays or pauses; Option-click opens the menu.
    pub fn create(
        ctx: egui::Context,
        commands: tokio::sync::mpsc::UnboundedSender<Command>,
    ) -> Result<Self, String> {
        let play_pause = MenuItem::new(crate::i18n::t("Відтворити/Пауза", "Play/Pause"), true, None);
        let quit = MenuItem::new(crate::i18n::t("Вийти", "Quit"), true, None);
        let menu = Menu::new();
        menu.append_items(&[&play_pause, &quit]).map_err(|e| e.to_string())?;

        let icon = TrayIconBuilder::new()
            .with_icon_templated(menu_bar_icon(false))
            .with_tooltip(crate::APP_NAME)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_menu_on_right_click(false)
            .build()
            .map_err(|e| e.to_string())?;
        ICON.with(|slot| *slot.borrow_mut() = Some(icon));

        let click_ctx = ctx.clone();
        let click_commands = commands.clone();
        TrayIconEvent::set_event_handler(Some(move |event| {
            let TrayIconEvent::Click { button, button_state: MouseButtonState::Up, .. } = event else { return };
            // tray-icon highlights the icon on a right press and clears it only when a menu closes.
            unhighlight();
            let modifiers = NSEvent::modifierFlags_class();
            match button {
                MouseButton::Left if modifiers.contains(NSEventModifierFlags::Option) => {
                    ICON.with(|slot| {
                        if let Some(icon) = slot.borrow().as_ref() {
                            icon.show_menu();
                        }
                    });
                }
                MouseButton::Left if !modifiers.contains(NSEventModifierFlags::Control) => panel::toggle(),
                MouseButton::Left | MouseButton::Right => {
                    let _ = click_commands.send(Command::TogglePlayPause);
                }
                _ => return,
            }
            click_ctx.request_repaint();
        }));

        let ids = MenuIds { play_pause: play_pause.id().clone(), quit: quit.id().clone() };
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
            if event.id == ids.quit {
                self::quit();
            } else if event.id == ids.play_pause {
                let _ = commands.send(Command::TogglePlayPause);
                ctx.request_repaint();
            }
        })));

        let tray = Self { shown: TrayState::default() };
        tray.label_for_voiceover(&tray.shown);
        tray.set_state_icon(false);
        Ok(tray)
    }

    pub fn status_item(&self) -> Option<objc2::rc::Retained<objc2_app_kit::NSStatusItem>> {
        ICON.with(|slot| slot.borrow().as_ref().and_then(|icon| icon.ns_status_item()))
    }

    /// Shows whether music plays: a record while it plays, the play symbol otherwise. The icon is
    /// still: macOS redraws every copy of a menu bar item on each change, so an animated icon would
    /// cost a tenth of a core for as long as music plays.
    pub fn show(&mut self, state: TrayState) {
        if state == self.shown {
            return;
        }
        if state.playing != self.shown.playing {
            self.set_state_icon(state.playing);
        }
        ICON.with(|slot| {
            if let Some(icon) = slot.borrow().as_ref() {
                let _ = icon.set_tooltip(Some(state.describe()));
            }
        });
        self.label_for_voiceover(&state);
        self.shown = state;
    }

    fn set_state_icon(&self, playing: bool) {
        if !playing {
            if let Some(image) = symbol("play.circle") {
                if self.set_image(&image) {
                    return;
                }
            }
        }
        ICON.with(|slot| {
            if let Some(icon) = slot.borrow().as_ref() {
                let _ = icon.set_icon_templated(Some(menu_bar_icon(playing)));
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

    fn label_for_voiceover(&self, state: &TrayState) {
        let Some(item) = self.status_item() else { return };
        let Some(mtm) = objc2::MainThreadMarker::new() else { return };
        if let Some(button) = item.button(mtm) {
            button.setAccessibilityLabel(Some(&NSString::from_str(&state.describe())));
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
    quit: MenuId,
}

/// A 36×36 (18 pt @2x) template image. Only alpha matters for a template image; macOS tints it
/// for light and dark menu bars. Playing: a record (disc, one groove, a label with its hole, a
/// lighter sheen). Otherwise a ring with a play triangle, the fallback for the system symbol.
fn menu_bar_icon(playing: bool) -> Icon {
    const SIZE: u32 = 36;
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    let c = (SIZE as f32 - 1.0) / 2.0;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (fx, fy) = (x as f32 - c, y as f32 - c);
            let alpha = if playing { record_alpha(fx, fy) } else { play_alpha(fx, fy) };
            rgba[((y * SIZE + x) * 4 + 3) as usize] = alpha;
        }
    }
    Icon::from_rgba(rgba, SIZE, SIZE).expect("valid icon")
}

fn record_alpha(fx: f32, fy: f32) -> u8 {
    let r = (fx * fx + fy * fy).sqrt();
    let angle = fy.atan2(fx).to_degrees();
    let gap = r > 16.5 || (11.0..=12.2).contains(&r) || (5.6..=7.0).contains(&r) || r <= 1.8;
    if gap {
        0
    } else if r > 7.0 && ((-75.0..=-35.0).contains(&angle) || (105.0..=145.0).contains(&angle)) {
        130
    } else {
        255
    }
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
