//! The egui panel (design D9): player block on top, segmented lists below. Renders from its own view
//! model and the Core's playback snapshot; never does I/O itself.

mod lists;
mod player_view;
mod style;
pub(crate) mod thumbs;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::audio::player::Snapshot;
use crate::core::{self, Command, CoreHandle, Deps, Event, Generated, ListKey, generated};
use crate::session::Browser;
use crate::shell::{Tray, TrayState, panel, tools};
use crate::update::{self, Updater};
use crate::ytm::{Page, Playlist, Shelf, Track};

const TOAST_FOR: Duration = Duration::from_secs(5);
const MARGIN: f32 = 16.0;

#[derive(Debug, Clone, PartialEq)]
enum Auth {
    Checking,
    SignedIn,
    /// The panel asks which browser to take the session from.
    SignedOut(Option<String>),
    /// The owner grants Full Disk Access so the app can read this browser's data.
    NeedsAccess(Browser),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Tab {
    Queue,
    Playlists,
    Likes,
    Podcasts,
    Search,
}

/// How often the Full Disk Access step checks whether the owner has granted it.
const ACCESS_CHECK_EVERY: Duration = Duration::from_secs(2);

/// System Settings, Privacy & Security, Full Disk Access.
const FULL_DISK_ACCESS_PANE: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles";

/// The app as a tile the owner drags into the Full Disk Access list: macOS lets no app grant that
/// access itself, nor ask for it with a prompt.
fn drag_tile(ui: &mut egui::Ui, bundle: &std::path::Path) {
    let icon = egui::Image::new(egui::include_image!("../../assets/icon-256.png"))
        .fit_to_exact_size(egui::vec2(72.0, 72.0))
        .sense(egui::Sense::drag());
    let response = ui.add(icon);
    ui.label(egui::RichText::new(crate::APP_NAME).color(style::TEXT));
    ui.label(egui::RichText::new(crate::i18n::t("перетягніть у список", "drag into the list")).small().color(style::SECONDARY));
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    if response.drag_started() {
        let _ = panel::drag_file(bundle);
    }
}

/// The `.app` this binary runs from; `None` when it runs outside a bundle, as with `cargo run`.
fn own_bundle() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    bundle_of(&exe)
}

fn bundle_of(exe: &std::path::Path) -> Option<std::path::PathBuf> {
    let bundle = exe.ancestors().nth(3)?;
    (bundle.extension()? == "app").then(|| bundle.to_path_buf())
}

/// Ids of generated playlists in `Playlist.id` are this prefix and the playlist's index.
const GENERATED_PREFIX: &str = "local:";

#[derive(Clone, PartialEq)]
enum Build {
    Idle,
    Running,
    Failed(String),
}

enum Load<T> {
    Loading,
    Loaded(T),
    Failed(String),
}

enum More {
    Idle,
    Loading,
    Failed(String),
}

struct TrackList {
    items: Vec<Track>,
    continuation: Option<String>,
    more: More,
}

pub struct PanelApp {
    core: CoreHandle,
    auth: Auth,
    missing_tools: Vec<&'static str>,
    frames: u64,
    /// Whether the panel has opened by itself, or no longer needs to, for sign-in after launch.
    greeted: bool,
    /// The browsers on this Mac the session can come from, looked up once.
    browsers: Vec<Browser>,
    /// When the Full Disk Access step last checked for the grant.
    access_checked: Instant,
    tab: Tab,
    /// Demo mode: when it started; the panel opens by itself once the startup frames are done.
    demo: Option<Instant>,
    shot_requested: bool,
    /// Demo mode: the track is moved forward once, after loading.
    demo_arranged: bool,
    library: Option<Load<Vec<Playlist>>>,
    /// Recommended playlist shelves of the home page.
    home: Option<Load<Vec<Shelf>>>,
    /// Playlists of new songs kept on the Mac, and the state of a build in progress.
    generated: Vec<Generated>,
    building: Build,
    open_playlist: Option<Playlist>,
    lists: HashMap<ListKey, Load<TrackList>>,
    /// Likes set from this panel, by video id, until the list the track came from is reloaded.
    liked: HashMap<String, bool>,
    query: String,
    /// Set by Cmd+F: the search field takes the focus when it is next drawn.
    focus_search: bool,
    searched: Option<ListKey>,
    toast: Option<(String, Instant)>,
    /// Seek bar position while the user drags it, before the seek is sent.
    seeking: Option<f32>,
    volume: Option<f32>,
    translucent: bool,
    tray: Tray,
    updater: Updater,
    _runtime: tokio::runtime::Runtime,
}

impl PanelApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
        let ctx = cc.egui_ctx.clone();
        let demo = crate::demo::requested_tab();
        let mut deps = Deps::live(runtime.handle());
        if demo.is_some() {
            deps = crate::demo::deps(deps);
        }
        let core = core::spawn(runtime.handle(), deps, Box::new(move || ctx.request_repaint()));
        let update_ctx = cc.egui_ctx.clone();
        let updater = Updater::start(runtime.handle(), move || update_ctx.request_repaint());
        let tray = Tray::create(cc.egui_ctx.clone(), core.commands.clone(), updater.clone())?;
        crate::media_keys::start(core.commands.clone(), core.playback.clone());
        panel::install(cc, tray.status_item())?;
        let translucent = !panel::prefers_solid_background() && panel::install_blur();
        egui_extras::install_image_loaders(&cc.egui_ctx);
        cc.egui_ctx.add_bytes_loader(Arc::new(thumbs::ThumbLoader::new(runtime.handle().clone())));
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        style::install_system_font(&cc.egui_ctx);
        // Covers are not kept while nobody sees them: the panel loads the ones it shows again from
        // the disk cache when it reopens. Demo covers live only in memory, so the demo keeps them.
        if crate::demo::requested_tab().is_none() {
            let ctx = cc.egui_ctx.clone();
            panel::on_hide(move || ctx.forget_all_images());
        }
        let mut app = Self {
            core,
            auth: Auth::Checking,
            missing_tools: tools::missing_tools(&tools::subprocess_path()),
            frames: 0,
            greeted: false,
            browsers: Browser::ALL.into_iter().filter(|b| b.installed()).collect(),
            access_checked: Instant::now(),
            tab: Tab::Playlists,
            demo: None,
            shot_requested: false,
            demo_arranged: false,
            library: None,
            home: None,
            generated: Vec::new(),
            building: Build::Idle,
            open_playlist: None,
            lists: HashMap::new(),
            liked: HashMap::new(),
            query: String::new(),
            focus_search: false,
            searched: None,
            toast: None,
            seeking: None,
            volume: None,
            translucent,
            tray,
            updater,
            _runtime: runtime,
        };
        if let Some(tab) = demo {
            app.start_demo(&cc.egui_ctx, &tab);
        } else if let Some(playlists) = generated::default_path().and_then(|path| generated::load(&path)) {
            app.set_generated(playlists);
        }
        Ok(app)
    }

    /// With `YTMUSIC_DEMO_SHOT=<file.png>`, saves the panel as drawn a few seconds into the demo
    /// and quits. The app reads its own frame, so no screen recording permission is needed.
    fn take_demo_shot(&mut self, ctx: &egui::Context) {
        let Some(started) = self.demo else { return };
        if !self.demo_arranged && started.elapsed() > Duration::from_millis(1500) {
            self.demo_arranged = true;
            self.send(Command::Seek(Duration::from_secs(74)));
        }
        if self.shot_requested || started.elapsed() < Duration::from_secs(3) {
            ctx.request_repaint_after(Duration::from_millis(200));
            return;
        }
        let Some(path) = std::env::var_os("YTMUSIC_DEMO_SHOT") else { return };
        self.shot_requested = true;
        ctx.request_screenshot(move |image| {
            crate::demo::save_shot(&image, std::path::Path::new(&path));
            std::process::exit(0);
        });
        ctx.request_repaint();
    }

    /// Demo mode (`YTMUSIC_DEMO`, debug builds): invented data, a track playing, the panel open.
    fn start_demo(&mut self, ctx: &egui::Context, tab: &str) {
        crate::demo::register_covers(ctx);
        self.set_generated(crate::demo::generated());
        self.tab = match tab {
            "queue" => Tab::Queue,
            "likes" => Tab::Likes,
            "podcasts" => Tab::Podcasts,
            _ => Tab::Playlists,
        };
        self.send(Command::PlayList { tracks: crate::demo::queue(), start: 0 });
        self.demo = Some(Instant::now());
    }

    fn send(&self, command: Command) {
        let _ = self.core.commands.send(command);
    }

    fn load_library(&mut self) {
        self.library = Some(Load::Loading);
        self.send(Command::LoadLibrary);
    }

    fn generate(&mut self) {
        self.building = Build::Running;
        self.send(Command::GeneratePlaylists);
    }

    /// Shows these generated playlists; their tracks go in as ready lists, so nothing fetches them.
    fn set_generated(&mut self, playlists: Vec<Generated>) {
        self.lists.retain(|key, _| !matches!(key, ListKey::Generated(_)));
        for (index, playlist) in playlists.iter().enumerate() {
            let list = TrackList { items: playlist.tracks.clone(), continuation: None, more: More::Idle };
            self.lists.insert(ListKey::Generated(index), Load::Loaded(list));
        }
        if self.open_playlist.as_ref().is_some_and(|p| p.id.starts_with(GENERATED_PREFIX)) {
            self.open_playlist = None;
        }
        self.generated = playlists;
    }

    fn load_home(&mut self) {
        self.home = Some(Load::Loading);
        self.send(Command::LoadHome);
    }

    fn load_list(&mut self, key: ListKey) {
        self.lists.insert(key.clone(), Load::Loading);
        self.send(Command::LoadTracks { key, continuation: None });
    }

    /// Loads a list the first time it is shown.
    fn ensure_list(&mut self, key: &ListKey) {
        if !self.lists.contains_key(key) {
            self.load_list(key.clone());
        }
    }

    fn load_more(&mut self, key: &ListKey) {
        let Some(Load::Loaded(list)) = self.lists.get_mut(key) else { return };
        let Some(continuation) = list.continuation.clone() else { return };
        if !matches!(list.more, More::Idle) {
            return;
        }
        list.more = More::Loading;
        self.send(Command::LoadTracks { key: key.clone(), continuation: Some(continuation) });
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Pong => {}
            Event::SignedIn => {
                self.auth = Auth::SignedIn;
                self.greeted = true;
                self.load_library();
                self.load_home();
            }
            Event::SignedOut(reason) => self.auth = Auth::SignedOut(reason),
            Event::NeedsDiskAccess(browser) => self.auth = Auth::NeedsAccess(browser),
            Event::TrackFailed(message) => self.toast = Some((message, Instant::now())),
            Event::Library(result) => {
                self.library = Some(match result {
                    Ok(playlists) => Load::Loaded(playlists),
                    Err(error) => Load::Failed(error),
                });
            }
            Event::Liked { track, liked, result } => self.on_liked(track, liked, result),
            Event::Generated(result) => match result {
                Ok(playlists) => {
                    self.set_generated(playlists);
                    self.building = Build::Idle;
                }
                Err(error) => self.building = Build::Failed(error),
            },
            Event::Home(result) => {
                self.home = Some(match result {
                    Ok(shelves) => Load::Loaded(shelves),
                    Err(error) => Load::Failed(error),
                });
            }
            Event::Tracks { key, page, appended } => self.on_tracks(key, page, appended),
        }
    }

    /// Liked on the account: what this panel set, else what the Likes list or the track's own list said.
    fn is_liked(&self, track: &Track) -> bool {
        if let Some(liked) = self.liked.get(&track.video_id) {
            return *liked;
        }
        let in_likes = matches!(self.lists.get(&ListKey::Liked), Some(Load::Loaded(list)) if list.items.iter().any(|t| t.video_id == track.video_id));
        track.liked || in_likes
    }

    fn toggle_like(&mut self, track: &Track) {
        let liked = !self.is_liked(track);
        self.liked.insert(track.video_id.clone(), liked);
        self.send(Command::SetLiked { track: track.clone(), liked });
    }

    fn on_liked(&mut self, track: Track, liked: bool, result: Result<(), String>) {
        if let Err(error) = result {
            self.liked.insert(track.video_id.clone(), !liked);
            self.toast = Some((crate::i18n::trf!("Не вдалося змінити вподобання: {error}", "Could not change the like: {error}"), Instant::now()));
            return;
        }
        let Some(Load::Loaded(list)) = self.lists.get_mut(&ListKey::Liked) else { return };
        list.items.retain(|t| t.video_id != track.video_id);
        if liked {
            list.items.insert(0, Track { liked: true, ..track });
        }
    }

    fn on_tracks(&mut self, key: ListKey, page: Result<Page<Track>, String>, appended: bool) {
        if !appended {
            let state = match page {
                Ok(page) => Load::Loaded(TrackList { items: page.items, continuation: page.continuation, more: More::Idle }),
                Err(error) => Load::Failed(error),
            };
            self.lists.insert(key, state);
            return;
        }
        let Some(Load::Loaded(list)) = self.lists.get_mut(&key) else { return };
        match page {
            Ok(page) => {
                list.items.extend(page.items);
                list.continuation = page.continuation;
                list.more = More::Idle;
            }
            Err(error) => list.more = More::Failed(error),
        }
    }

    /// After launch, opens the panel by itself once when it has a step for the owner (sign in, grant
    /// access, install a tool), so a fresh install leads straight into the setup.
    fn greet(&mut self, ctx: &egui::Context) {
        if self.greeted || (self.missing_tools.is_empty() && !matches!(self.auth, Auth::SignedOut(_) | Auth::NeedsAccess(_))) {
            return;
        }
        if self.frames < 3 {
            // The startup frames hide the window; come back once they are done.
            ctx.request_repaint();
            return;
        }
        self.greeted = true;
        panel::show();
    }

    /// Goes on with sign-in by itself as soon as the owner has granted Full Disk Access.
    fn wait_for_access(&mut self, ctx: &egui::Context, browser: Browser) {
        ctx.request_repaint_after(ACCESS_CHECK_EVERY);
        if self.access_checked.elapsed() < ACCESS_CHECK_EVERY {
            return;
        }
        self.access_checked = Instant::now();
        if !crate::session::blocked(browser) {
            self.sign_in(browser);
        }
    }

    fn sign_in(&mut self, browser: Browser) {
        self.auth = Auth::Checking;
        self.send(Command::SignIn(browser));
    }

    /// Asks which browser the owner is signed in to YouTube in.
    fn signed_out_screen(&mut self, ui: &mut egui::Ui, reason: Option<String>) {
        let t = crate::i18n::t;
        ui.vertical_centered(|ui| {
            ui.add_space(160.0);
            ui.label(egui::RichText::new(crate::APP_NAME).size(20.0).strong().color(style::TEXT));
            ui.add_space(8.0);
            ui.label(egui::RichText::new(t("У якому браузері ви ввійшли в YouTube?", "Which browser are you signed in to YouTube in?")).color(style::TEXT));
            ui.add_space(12.0);
            for browser in self.browsers.clone() {
                if ui.add_sized([200.0, 28.0], egui::Button::new(browser.name())).clicked() {
                    self.sign_in(browser);
                }
                ui.add_space(4.0);
            }
            if self.browsers.is_empty() {
                ui.label(egui::RichText::new(t("Не знайдено жодного підтримуваного браузера.", "No supported browser found.")).color(style::SECONDARY));
            }
            ui.add_space(8.0);
            ui.add(egui::Label::new(egui::RichText::new(t(
                "Дзиґа прочитає з нього лише cookies YouTube і не зберігатиме їх на диску.",
                "The app reads only YouTube's cookies from it and does not keep them on disk.",
            )).small().color(style::SECONDARY)).wrap());
            if let Some(reason) = reason {
                ui.add_space(12.0);
                ui.add(egui::Label::new(egui::RichText::new(&reason).color(style::TEXT)).wrap());
            }
        });
    }

    /// The Full Disk Access step: the app checks by itself and goes on once it is granted.
    fn access_screen(&mut self, ui: &mut egui::Ui, browser: Browser) {
        let t = crate::i18n::t;
        ui.vertical_centered(|ui| {
            ui.add_space(120.0);
            ui.label(egui::RichText::new(crate::APP_NAME).size(20.0).strong().color(style::TEXT));
            ui.add_space(12.0);
            let text = crate::session::SessionError::PrivacyBlocked(browser).to_string();
            ui.add(egui::Label::new(egui::RichText::new(text).color(style::TEXT)).wrap());
            ui.add_space(12.0);
            if ui.button(t("Відкрити налаштування", "Open Settings")).clicked() {
                let _ = std::process::Command::new("/usr/bin/open").arg(FULL_DISK_ACCESS_PANE).spawn();
            }
            if let Some(bundle) = own_bundle() {
                ui.add_space(16.0);
                drag_tile(ui, &bundle);
            }
            ui.add_space(16.0);
            if ui.small_button(t("Вибрати інший браузер", "Choose another browser")).clicked() {
                self.auth = Auth::Checking;
                self.send(Command::SignOut);
            }
        });
    }

    fn missing_tools_screen(&self, ui: &mut egui::Ui) {
        ui.add_space(24.0);
        ui.heading(crate::i18n::t("Бракує програм", "Missing tools"));
        ui.label(crate::i18n::t("Встановіть їх через Homebrew і перезапустіть застосунок:", "Install them with Homebrew and restart the app:"));
        for tool in &self.missing_tools {
            ui.monospace(tools::install_command(tool));
        }
    }

    fn main_screen(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        let margin = MARGIN as i8;
        let header = egui::Frame::NONE.inner_margin(egui::Margin { left: margin, right: margin, top: margin, bottom: 10 }).show(ui, |ui| {
            self.compact_player(ui, snapshot);
            ui.add_space(14.0);
            self.tabs(ui);
        });
        let line = header.response.rect;
        ui.painter().hline(line.x_range(), line.bottom(), egui::Stroke::new(1.0, egui::Color32::from_white_alpha(14)));
        egui::ScrollArea::vertical().id_salt(self.tab).auto_shrink(false).show(ui, |ui| {
            egui::Frame::NONE.inner_margin(egui::Margin { left: margin, right: margin, top: 10, bottom: margin }).show(ui, |ui| {
                self.tab_content(ui, snapshot);
            });
        });
    }

    /// Esc closes the panel, Space plays or pauses when no control has the keyboard focus (a
    /// focused control takes Space itself), Cmd+F opens the search.
    fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers};
        let nothing_focused = ctx.memory(|m| m.focused().is_none());
        let (escape, space, find) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::Escape),
                nothing_focused && i.consume_key(Modifiers::NONE, Key::Space),
                i.consume_key(Modifiers::COMMAND, Key::F),
            )
        });
        if escape {
            panel::hide();
        }
        if !matches!(self.auth, Auth::SignedIn) {
            return;
        }
        if space {
            self.send(Command::TogglePlayPause);
        }
        if find {
            self.tab = Tab::Search;
            self.focus_search = true;
        }
    }

    /// A line above everything else while an update is offered, being installed, or failed.
    fn update_line(&mut self, ui: &mut egui::Ui) {
        let t = crate::i18n::t;
        let state = self.updater.state();
        if state == update::State::Idle {
            return;
        }
        let margin = MARGIN as i8;
        egui::Frame::NONE.fill(egui::Color32::from_white_alpha(10)).inner_margin(egui::Margin::symmetric(margin, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            match &state {
                update::State::Available(release) => {
                    ui.label(crate::i18n::trf!(
                        "Доступна версія {}, у вас {}",
                        "Version {} is available, you have {}",
                        release.version,
                        update::Version::current()
                    ));
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui.button(t("Завантажити", "Download")).clicked() {
                            self.updater.install();
                        }
                        if ui.small_button(t("Не зараз", "Not now")).clicked() {
                            self.updater.dismiss();
                        }
                    });
                }
                update::State::Installing(release) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(crate::i18n::trf!("Оновлюю до {}…", "Updating to {}…", release.version));
                    });
                }
                update::State::Failed(release, reason) => {
                    ui.label(crate::i18n::trf!("Не вдалося оновити до {}: {reason}", "Could not update to {}: {reason}", release.version));
                    ui.horizontal(|ui| {
                        if ui.button(t("Ще раз", "Try again")).clicked() {
                            self.updater.install();
                        }
                        if ui.small_button(t("Не зараз", "Not now")).clicked() {
                            self.updater.dismiss();
                        }
                    });
                }
                update::State::Idle => {}
            }
        });
    }

    fn toast(&mut self, ui: &mut egui::Ui) {
        let Some((message, since)) = &self.toast else { return };
        if since.elapsed() > TOAST_FOR {
            self.toast = None;
            return;
        }
        let width = ui.max_rect().width() - 2.0 * MARGIN - 24.0;
        let message = message.clone();
        egui::Area::new(egui::Id::unique("toast"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -12.0])
            .show(ui.ctx(), |ui| {
                egui::Frame::NONE
                    .fill(egui::Color32::from_rgb(58, 28, 34))
                    .corner_radius(8)
                    .inner_margin(egui::Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_max_width(width);
                        ui.label(egui::RichText::new(message).size(13.0).color(style::TEXT));
                    });
            });
        ui.ctx().request_repaint_after(Duration::from_millis(500));
    }
}

impl eframe::App for PanelApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frames += 1;
        if self.frames == 2 {
            // eframe showed the (transparent) window after frame 1; take it off screen.
            panel::hide();
        } else if self.frames == 3 && self.demo.is_some() {
            panel::show();
        } else if self.frames == 1 {
            ctx.request_repaint();
        }
        while let Ok(event) = self.core.events.try_recv() {
            self.handle(event);
        }
        self.shortcuts(ctx);
        let state = {
            let playback = self.core.playback.lock().unwrap();
            TrayState { playing: playback.playing, track: playback.current.as_ref().map(|t| (t.title.clone(), t.artists.clone())) }
        };
        self.tray.show(state);
        let offered = match self.updater.state() {
            update::State::Available(release) | update::State::Failed(release, _) => Some(release.version),
            update::State::Idle | update::State::Installing(_) => None,
        };
        self.tray.show_update(offered);
        // Keeps the panel above System Settings while the owner drags the app into Full Disk Access.
        let needs_access = match self.auth {
            Auth::NeedsAccess(browser) => Some(browser),
            _ => None,
        };
        panel::set_pinned(needs_access.is_some());
        if let Some(browser) = needs_access {
            self.wait_for_access(ctx, browser);
        }
        self.greet(ctx);
        panel::hide_if_focus_lost();
        self.take_demo_shot(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let background = if self.translucent { style::translucent_bg() } else { style::SOLID_BG };
        ui.painter().rect_filled(ui.max_rect(), 12, background);
        self.update_line(ui);
        if !self.missing_tools.is_empty() {
            self.missing_tools_screen(ui);
            return;
        }
        match self.auth.clone() {
            Auth::Checking => {
                ui.vertical_centered(|ui| {
                    ui.add_space(260.0);
                    ui.spinner();
                });
            }
            Auth::SignedOut(reason) => self.signed_out_screen(ui, reason),
            Auth::NeedsAccess(browser) => self.access_screen(ui, browser),
            Auth::SignedIn => {
                let snapshot = self.core.playback.lock().unwrap().clone();
                self.main_screen(ui, &snapshot);
                if snapshot.playing || snapshot.loading {
                    ui.ctx().request_repaint_after(Duration::from_millis(250));
                }
            }
        }
        self.toast(ui);
    }
}

#[cfg(test)]
mod bundle_tests {
    use super::bundle_of;
    use std::path::Path;

    #[test]
    fn bundle_is_found_only_for_a_binary_inside_an_app() {
        assert_eq!(
            bundle_of(Path::new("/Applications/ytmusic-tray.app/Contents/MacOS/ytmusic-tray")).as_deref(),
            Some(Path::new("/Applications/ytmusic-tray.app"))
        );
        assert_eq!(bundle_of(Path::new("/Users/me/ytmusic-tray/target/debug/ytmusic-tray")), None);
        assert_eq!(bundle_of(Path::new("/ytmusic-tray")), None);
    }
}
