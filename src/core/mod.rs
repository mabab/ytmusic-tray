//! Core actor: owns application state, receives `Command`s from the UI and replies with `Event`s.

pub mod generated;
pub mod likes_journal;
pub mod youtube;

use std::collections::HashSet;
use std::future::Future;
use std::sync::mpsc as std_mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::mpsc;

use crate::audio::loader::{LiveLoader, Loader};
use crate::audio::output::{Output, RodioOutput};
use crate::audio::player::{Effect, LoadRequest, Loaded, Player, Snapshot};
use crate::extract::{ExtractFuture, LinkCache, Prefetcher, Priority, YtDlp};
use crate::session::{self, Browser, Session, SessionError};
use crate::ytm::{Client, Page, Playlist, Shelf, Track, YtmError};
pub use generated::Generated;
pub use youtube::ListKey;
use youtube::{LiveYouTube, YouTube, YtFuture};

/// Links prepared in the background when a list opens (spec "Upcoming tracks prepared ahead").
const PREPARE_FIRST: usize = 5;
/// Links prepared for the tracks after the next one whenever the current track changes, so
/// skipping ahead does not wait for yt-dlp (about 4 s a track). The next one the player loads itself.
const PREPARE_AHEAD: usize = 4;

/// Video ids to prepare for `snapshot`: the available tracks after the next one.
fn ahead(snapshot: &Snapshot) -> Vec<String> {
    snapshot
        .upcoming
        .iter()
        .skip(1)
        .filter(|(_, t)| t.available)
        .take(PREPARE_AHEAD)
        .map(|(_, t)| t.video_id.clone())
        .collect()
}

const TICK: Duration = Duration::from_millis(250);

fn session_ended() -> &'static str {
    crate::i18n::t(
        "Сесія YouTube завершилась. Увійдіть на music.youtube.com у браузері й виберіть його нижче.",
        "Your YouTube session has ended. Sign in on music.youtube.com in your browser and choose it below.",
    )
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    #[cfg_attr(not(test), allow(dead_code))]
    Ping,
    /// Take the session from this browser and remember the choice.
    SignIn(Browser),
    /// Forget the chosen browser, so the panel asks again.
    SignOut,
    LoadLibrary,
    /// Recommended playlist shelves of the home page.
    LoadHome,
    /// Like the song on the account, or with `liked == false` remove the like.
    SetLiked { track: Track, liked: bool },
    /// Build the generated playlists anew from the liked songs.
    GeneratePlaylists,
    /// The first page of a list, or the next one when `continuation` is set.
    LoadTracks { key: ListKey, continuation: Option<String> },
    /// Play `tracks[start]` and queue the rest of the list after it.
    PlayList { tracks: Vec<Track>, start: usize },
    TogglePlayPause,
    Next,
    Previous,
    Seek(Duration),
    SetVolume(f32),
    /// Jump to a queue index from the Queue tab.
    JumpTo(usize),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Pong,
    SignedIn,
    /// `Some(message)` when an attempt failed; `None` when there simply is no session yet.
    SignedOut(Option<String>),
    /// macOS keeps the app out of this browser's data until the owner grants Full Disk Access.
    NeedsDiskAccess(Browser),
    /// A track could not be played; the message is for the panel.
    TrackFailed(String),
    Library(Result<Vec<Playlist>, String>),
    Home(Result<Vec<Shelf>, String>),
    /// Answer to `SetLiked`: on `Err` the like did not change on the account.
    Liked { track: Track, liked: bool, result: Result<(), String> },
    Generated(Result<Vec<Generated>, String>),
    /// `appended` when this page continues the list instead of replacing it.
    Tracks { key: ListKey, page: Result<Page<Track>, String>, appended: bool },
}

/// Wakes the UI after an event was queued. The real app passes `egui::Context::request_repaint`.
pub type Waker = Box<dyn Fn() + Send + Sync>;

pub type SessionReader = Arc<dyn Fn(Browser) -> Result<Session, SessionError> + Send + Sync>;
/// Saves the owner's choice of browser, or with `None` forgets it.
pub type BrowserChooser = Arc<dyn Fn(Option<Browser>) + Send + Sync>;

pub type OutputOpener = Arc<dyn Fn() -> Result<Box<dyn Output>, String> + Send + Sync>;
/// Records a like (`true`) or unlike that went through on the account.
pub type LikeRecorder = Arc<dyn Fn(&Track, bool) + Send + Sync>;
/// Keeps freshly built generated playlists on the Mac.
pub type GeneratedStore = Arc<dyn Fn(&[Generated]) + Send + Sync>;

/// Prepares stream links for these video ids in the background.
pub type Preparer = Arc<dyn Fn(Vec<String>, Option<Session>) + Send + Sync>;

pub struct Deps {
    pub read_session: SessionReader,
    /// The browser chosen at an earlier start.
    pub browser: Option<Browser>,
    pub choose_browser: BrowserChooser,
    pub loader: Arc<dyn Loader>,
    pub open_output: OutputOpener,
    pub youtube: Arc<dyn YouTube>,
    pub prepare: Preparer,
    pub record_like: LikeRecorder,
    pub store_generated: GeneratedStore,
}

impl Deps {
    pub fn live(runtime: &tokio::runtime::Handle) -> Self {
        let cache = Arc::new(Mutex::new(LinkCache::default()));
        let prefetch_session: Arc<Mutex<Option<Session>>> = Arc::default();
        let slot = prefetch_session.clone();
        let extractor = move |video_id: String| -> ExtractFuture {
            let session = slot.lock().unwrap().clone();
            Box::pin(async move { YtDlp.stream_link(&video_id, session.as_ref()).await })
        };
        let prefetcher = Prefetcher::new(cache.clone(), Arc::new(extractor));
        prefetcher.start(runtime);
        Self {
            read_session: Arc::new(session::from_browser),
            browser: session::chosen(),
            choose_browser: Arc::new(session::choose),
            loader: Arc::new(LiveLoader::new(cache, runtime.clone())),
            open_output: Arc::new(|| RodioOutput::open().map(|o| Box::new(o) as Box<dyn Output>)),
            youtube: Arc::new(LiveYouTube(Arc::new(Client::new()))),
            prepare: Arc::new(move |ids, session| {
                *prefetch_session.lock().unwrap() = session;
                prefetcher.clear_low();
                for id in ids {
                    prefetcher.enqueue(&id, Priority::Low);
                }
            }),
            store_generated: Arc::new(|playlists| {
                let Some(path) = generated::default_path() else { return };
                if let Err(error) = generated::save(&path, playlists) {
                    eprintln!("could not save the generated playlists: {error}");
                }
            }),
            record_like: Arc::new(|track, liked| {
                let Some(path) = likes_journal::default_path() else { return };
                if let Err(error) = likes_journal::append(&path, track, liked) {
                    eprintln!("could not write the likes journal: {error}");
                }
            }),
        }
    }
}

/// Liked songs read as seeds and as songs to leave out (spec "Generated playlists of new songs").
const LIKED_PAGES: usize = 3;

/// Reads the liked songs, then grows each seed group's radios into a playlist of new songs.
fn build_generated(youtube: Arc<dyn YouTube>, session: Session) -> YtFuture<Vec<Generated>> {
    Box::pin(async move {
        let mut liked = Vec::new();
        let mut continuation = None;
        for _ in 0..LIKED_PAGES {
            let page = youtube.tracks(ListKey::Liked, continuation, session.clone()).await?;
            liked.extend(page.items);
            continuation = page.continuation;
            if continuation.is_none() {
                break;
            }
        }
        let mut taken: HashSet<String> = liked.iter().map(|t| t.video_id.clone()).collect();
        let mut playlists = Vec::new();
        for seeds in generated::seed_groups(&liked) {
            let mut radios = Vec::new();
            for seed in &seeds {
                radios.push(youtube.radio(seed.video_id.clone(), session.clone()).await?);
            }
            let tracks = generated::merge(&radios, &mut taken);
            if !tracks.is_empty() {
                playlists.push(Generated { title: generated::title(&seeds), tracks });
            }
        }
        if playlists.is_empty() {
            return Err(YtmError::Parse(crate::i18n::t("немає вподобаних пісень, з яких можна зібрати плейлисти", "no liked songs to build playlists from").into()));
        }
        Ok(playlists)
    })
}

/// What a YouTube call learned about the session.
#[derive(Debug)]
enum SessionUpdate {
    Same,
    /// Re-read from the browser after YouTube said signed out, and the retry went through.
    Fresh(Session),
    /// This session was rejected even after re-reading: the panel must show Sign in, unless the
    /// owner has signed in anew in the meantime.
    Ended(Session),
}

/// Runs a YouTube call. When YouTube says signed out, re-reads the session from the browser once
/// and retries with it: the browser may hold renewed cookies.
async fn call_with_retry<T, F, Fut>(
    session: Option<Session>,
    reader: SessionReader,
    browser: Option<Browser>,
    op: F,
) -> (Result<T, YtmError>, SessionUpdate)
where
    F: Fn(Session) -> Fut,
    Fut: Future<Output = Result<T, YtmError>>,
{
    let Some(session) = session else {
        return (Err(YtmError::SignedOut), SessionUpdate::Same);
    };
    match op(session.clone()).await {
        Err(YtmError::SignedOut) => {}
        other => return (other, SessionUpdate::Same),
    }
    let Some(browser) = browser else {
        return (Err(YtmError::SignedOut), SessionUpdate::Ended(session));
    };
    let fresh = match tokio::task::spawn_blocking(move || reader(browser)).await {
        Ok(Ok(fresh)) => fresh,
        Ok(Err(SessionError::NoYoutubeSession(_))) => {
            return (Err(YtmError::SignedOut), SessionUpdate::Ended(session));
        }
        // A locked Keychain or a refused file says nothing about the session: keep it.
        _ => return (Err(YtmError::SignedOut), SessionUpdate::Same),
    };
    match op(fresh.clone()).await {
        Err(YtmError::SignedOut) => (Err(YtmError::SignedOut), SessionUpdate::Ended(session)),
        other => (other, SessionUpdate::Fresh(fresh)),
    }
}

pub struct CoreHandle {
    pub commands: mpsc::UnboundedSender<Command>,
    pub events: std_mpsc::Receiver<Event>,
    /// The latest playback state. Shared instead of sent as events, so nothing piles up while the
    /// panel is hidden and not reading.
    pub playback: Arc<Mutex<Snapshot>>,
}

enum Internal {
    Loaded(LoadRequest, Result<Loaded, String>),
    Radio(Result<Vec<Track>, YtmError>, SessionUpdate),
    Library(Result<Vec<Playlist>, YtmError>, SessionUpdate),
    Home(Result<Vec<Shelf>, YtmError>, SessionUpdate),
    Liked { track: Track, liked: bool, result: Result<(), YtmError>, update: SessionUpdate },
    Generated(Result<Vec<Generated>, YtmError>, SessionUpdate),
    Tracks { key: ListKey, appended: bool, result: Result<Page<Track>, YtmError>, update: SessionUpdate },
}

struct Core {
    deps: Deps,
    session: Option<Session>,
    events: std_mpsc::Sender<Event>,
    waker: Waker,
    player: Option<Player>,
    playback: Arc<Mutex<Snapshot>>,
    internal: mpsc::UnboundedSender<Internal>,
    /// The track whose upcoming links were last prepared.
    prepared_for: Option<String>,
    /// Where the session comes from; `None` until the owner chooses.
    browser: Option<Browser>,
}

impl Core {
    fn new(deps: Deps, events: std_mpsc::Sender<Event>, waker: Waker, internal: mpsc::UnboundedSender<Internal>) -> Self {
        let browser = deps.browser;
        Self { deps, session: None, events, waker, player: None, playback: Arc::default(), internal, prepared_for: None, browser }
    }

    fn emit(&self, event: Event) -> bool {
        let ok = self.events.send(event).is_ok();
        (self.waker)();
        ok
    }

    async fn read_session(&self, browser: Browser) -> Result<Session, SessionError> {
        let reader = self.deps.read_session.clone();
        tokio::task::spawn_blocking(move || reader(browser))
            .await
            .unwrap_or_else(|e| Err(SessionError::Other(browser, e.to_string())))
    }

    /// Reads the session from the chosen browser; with none chosen the panel asks which one.
    async fn sign_in(&mut self) {
        let Some(browser) = self.browser else {
            self.emit(Event::SignedOut(None));
            return;
        };
        match self.read_session(browser).await {
            Ok(session) => {
                self.session = Some(session);
                self.emit(Event::SignedIn);
            }
            Err(SessionError::PrivacyBlocked(browser)) => {
                self.emit(Event::NeedsDiskAccess(browser));
            }
            Err(error) => {
                self.emit(Event::SignedOut(Some(error.to_string())));
            }
        }
    }

    fn sign_out(&mut self) {
        self.session = None;
        self.browser = None;
        (self.deps.choose_browser)(None);
        self.emit(Event::SignedOut(None));
    }

    /// Runs a YouTube call with the current session. When YouTube says the session is signed out,
    /// re-reads the session from the browser once and retries; if that fails too, drops the session and
    /// tells the UI to show the sign-in button.
    #[cfg(test)]
    async fn with_session<T, F, Fut>(&mut self, op: F) -> Result<T, YtmError>
    where
        F: Fn(Session) -> Fut,
        Fut: Future<Output = Result<T, YtmError>>,
    {
        let (result, update) = call_with_retry(self.session.clone(), self.deps.read_session.clone(), self.browser, op).await;
        self.apply_session(update);
        result
    }

    fn apply_session(&mut self, update: SessionUpdate) {
        match update {
            SessionUpdate::Same => {}
            SessionUpdate::Fresh(session) => self.session = Some(session),
            SessionUpdate::Ended(rejected) => {
                let current = self.session.as_ref().map(Session::cookie_header);
                if current != Some(rejected.cookie_header()) {
                    return;
                }
                self.session = None;
                self.emit(Event::SignedOut(Some(session_ended().into())));
            }
        }
    }

    /// Runs a YouTube call as a task, so playback commands never wait for the network.
    fn spawn_call<T, Op, Done>(&self, op: Op, done: Done)
    where
        T: Send + 'static,
        Op: Fn(Session) -> YtFuture<T> + Send + Sync + 'static,
        Done: FnOnce(Result<T, YtmError>, SessionUpdate) -> Internal + Send + 'static,
    {
        let (session, reader, browser, internal) = (self.session.clone(), self.deps.read_session.clone(), self.browser, self.internal.clone());
        tokio::spawn(async move {
            let (result, update) = call_with_retry(session, reader, browser, op).await;
            let _ = internal.send(done(result, update));
        });
    }

    async fn handle(&mut self, command: Command) -> bool {
        match command {
            Command::Ping => self.emit(Event::Pong),
            Command::SignIn(browser) => {
                self.browser = Some(browser);
                (self.deps.choose_browser)(Some(browser));
                self.sign_in().await;
                true
            }
            Command::SignOut => {
                self.sign_out();
                true
            }
            Command::LoadLibrary => {
                let youtube = self.deps.youtube.clone();
                self.spawn_call(move |s| youtube.library(s), Internal::Library);
                true
            }
            Command::LoadHome => {
                let youtube = self.deps.youtube.clone();
                self.spawn_call(move |s| youtube.home(s), Internal::Home);
                true
            }
            Command::SetLiked { track, liked } => {
                let youtube = self.deps.youtube.clone();
                let id = track.video_id.clone();
                self.spawn_call(
                    move |s| youtube.set_liked(id.clone(), liked, s),
                    move |result, update| Internal::Liked { track, liked, result, update },
                );
                true
            }
            Command::GeneratePlaylists => {
                let youtube = self.deps.youtube.clone();
                self.spawn_call(move |s| build_generated(youtube.clone(), s), Internal::Generated);
                true
            }
            Command::LoadTracks { key, continuation } => {
                let youtube = self.deps.youtube.clone();
                let appended = continuation.is_some();
                let call_key = key.clone();
                self.spawn_call(
                    move |s| youtube.tracks(call_key.clone(), continuation.clone(), s),
                    move |result, update| Internal::Tracks { key, appended, result, update },
                );
                true
            }
            Command::PlayList { tracks, start } => {
                if let Some(player) = self.player_mut() {
                    let effects = player.play_list(&tracks, start);
                    self.apply(effects);
                }
                true
            }
            other => {
                let Some(player) = self.player.as_mut() else {
                    return true;
                };
                let effects = match other {
                    Command::TogglePlayPause => player.toggle(),
                    Command::Next => player.next(),
                    Command::Previous => player.previous(),
                    Command::Seek(position) => player.seek(position),
                    Command::SetVolume(volume) => player.set_volume(volume),
                    Command::JumpTo(index) => player.jump(index),
                    _ => vec![],
                };
                self.apply(effects);
                true
            }
        }
    }

    /// The player, opening the audio device on first use.
    fn player_mut(&mut self) -> Option<&mut Player> {
        if self.player.is_none() {
            match (self.deps.open_output)() {
                Ok(output) => self.player = Some(Player::new(output)),
                Err(error) => {
                    self.emit(Event::TrackFailed(error));
                    return None;
                }
            }
        }
        self.player.as_mut()
    }

    fn apply(&mut self, effects: Vec<Effect>) {
        let mut changed = false;
        for effect in effects {
            match effect {
                Effect::Changed => changed = true,
                Effect::Failed(title, reason) => {
                    self.emit(Event::TrackFailed(crate::i18n::trf!("Не вдалося відтворити «{title}»: {reason}", "Could not play “{title}”: {reason}")));
                }
                Effect::Load(request) => {
                    let load = self.deps.loader.load(request.track.clone(), self.session.clone());
                    let internal = self.internal.clone();
                    tokio::spawn(async move {
                        let _ = internal.send(Internal::Loaded(request, load.await));
                    });
                }
                Effect::NeedRadio(seed) => {
                    let youtube = self.deps.youtube.clone();
                    self.spawn_call(move |s| youtube.radio(seed.clone(), s), Internal::Radio);
                }
            }
        }
        if changed {
            self.publish();
            (self.waker)();
        }
    }

    fn publish(&mut self) {
        let Some(player) = &self.player else { return };
        let snapshot = player.snapshot();
        let current = snapshot.current.as_ref().map(|t| t.video_id.clone());
        if current.is_some() && current != self.prepared_for {
            (self.deps.prepare)(ahead(&snapshot), self.session.clone());
            self.prepared_for = current;
        }
        *self.playback.lock().unwrap() = snapshot;
    }

    fn on_internal(&mut self, message: Internal) {
        match message {
            Internal::Library(result, update) => {
                self.apply_session(update);
                self.emit(Event::Library(result.map_err(|e| e.to_string())));
            }
            Internal::Liked { track, liked, result, update } => {
                self.apply_session(update);
                if result.is_ok() {
                    (self.deps.record_like)(&track, liked);
                }
                self.emit(Event::Liked { track, liked, result: result.map_err(|e| e.to_string()) });
            }
            Internal::Generated(result, update) => {
                self.apply_session(update);
                if let Ok(playlists) = &result {
                    (self.deps.store_generated)(playlists);
                }
                self.emit(Event::Generated(result.map_err(|e| e.to_string())));
            }
            Internal::Home(result, update) => {
                self.apply_session(update);
                self.emit(Event::Home(result.map_err(|e| e.to_string())));
            }
            Internal::Tracks { key, appended, result, update } => {
                self.apply_session(update);
                if let (Ok(page), false) = (&result, appended) {
                    let first: Vec<String> = page
                        .items
                        .iter()
                        .filter(|t| t.available)
                        .take(PREPARE_FIRST)
                        .map(|t| t.video_id.clone())
                        .collect();
                    (self.deps.prepare)(first, self.session.clone());
                }
                self.emit(Event::Tracks { key, page: result.map_err(|e| e.to_string()), appended });
            }
            Internal::Radio(result, update) => {
                self.apply_session(update);
                let (Some(player), Ok(tracks)) = (self.player.as_mut(), result) else { return };
                let effects = player.extend_radio(tracks);
                self.apply(effects);
            }
            Internal::Loaded(request, result) => {
                let Some(player) = self.player.as_mut() else { return };
                let effects = player.on_loaded(request, result);
                self.apply(effects);
            }
        }
    }

    fn on_tick(&mut self) {
        let Some(player) = self.player.as_mut() else { return };
        let effects = player.tick();
        let playing = player.is_playing();
        let position = player.position();
        // apply() publishes the whole snapshot only when the track changed.
        let changed = effects.iter().any(|effect| matches!(effect, Effect::Changed));
        self.apply(effects);
        if playing && !changed {
            // Position only, without copying the queue: the panel repaints on its own schedule
            // while visible.
            self.playback.lock().unwrap().position = position;
        }
    }
}

/// Spawns the Core actor on `runtime` and returns the UI side of its channels. The actor signs in
/// with the kept session right away.
pub fn spawn(runtime: &tokio::runtime::Handle, deps: Deps, waker: Waker) -> CoreHandle {
    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel();
    let (evt_tx, evt_rx) = std_mpsc::channel();
    let (internal_tx, mut internal_rx) = mpsc::unbounded_channel();
    let mut core = Core::new(deps, evt_tx, waker, internal_tx);
    let playback = core.playback.clone();
    runtime.spawn(async move {
        core.sign_in().await;
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                command = cmd_rx.recv() => match command {
                    Some(command) => if !core.handle(command).await { break },
                    None => break,
                },
                Some(message) = internal_rx.recv() => core.on_internal(message),
                _ = tick.tick() => core.on_tick(),
            }
        }
    });
    CoreHandle { commands: cmd_tx, events: evt_rx, playback }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::session::SessionCookie;
    use std::time::Duration;

    pub fn fake_session() -> Session {
        Session::new(vec![SessionCookie {
            domain: ".youtube.com".into(),
            path: "/".into(),
            secure: true,
            expires: None,
            name: "SAPISID".into(),
            value: "x".into(),
        }])
        .unwrap()
    }

    fn start(reader: impl Fn() -> Result<Session, SessionError> + Send + Sync + 'static) -> (tokio::runtime::Runtime, CoreHandle) {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let core = spawn(rt.handle(), test_deps(reader), Box::new(|| {}));
        (rt, core)
    }

    /// Canned YouTube answers; anything not set fails with a network error.
    #[derive(Default)]
    struct FakeYouTube {
        library: Option<Vec<Playlist>>,
        home: Option<Vec<Shelf>>,
        liked: Option<()>,
        tracks: Option<Page<Track>>,
        radio: Option<Vec<Track>>,
    }

    fn canned<T: Clone + Send + 'static>(value: &Option<T>) -> YtFuture<T> {
        let value = value.clone();
        Box::pin(async move { value.ok_or_else(|| YtmError::Network("not set in this test".into())) })
    }

    impl YouTube for FakeYouTube {
        fn library(&self, _: Session) -> YtFuture<Vec<Playlist>> {
            canned(&self.library)
        }
        fn home(&self, _: Session) -> YtFuture<Vec<Shelf>> {
            canned(&self.home)
        }
        fn set_liked(&self, _: String, _: bool, _: Session) -> YtFuture<()> {
            canned(&self.liked)
        }
        fn tracks(&self, _: ListKey, _: Option<String>, _: Session) -> YtFuture<Page<Track>> {
            canned(&self.tracks)
        }
        fn radio(&self, _: String, _: Session) -> YtFuture<Vec<Track>> {
            canned(&self.radio)
        }
    }

    /// Deps whose audio and YouTube parts fail loudly: tests that need them build their own.
    fn test_deps(reader: impl Fn() -> Result<Session, SessionError> + Send + Sync + 'static) -> Deps {
        struct NoLoader;
        impl Loader for NoLoader {
            fn load(&self, _: Track, _: Option<Session>) -> crate::audio::loader::LoadFuture {
                Box::pin(async { Err("no loader in this test".into()) })
            }
        }
        Deps {
            read_session: Arc::new(move |_| reader()),
            browser: Some(Browser::Chrome),
            choose_browser: Arc::new(|_| {}),
            loader: Arc::new(NoLoader),
            open_output: Arc::new(|| Err("no audio in this test".into())),
            youtube: Arc::new(FakeYouTube::default()),
            prepare: Arc::new(|_, _| {}),
            record_like: Arc::new(|_, _| {}),
            store_generated: Arc::new(|_| {}),
        }
    }

    fn next(core: &CoreHandle) -> Event {
        core.events.recv_timeout(Duration::from_secs(2)).unwrap()
    }

    #[test]
    fn radio_extends_the_queue_and_playback_continues() {
        use crate::audio::output::fake::FakeOutput;
        use crate::audio::queue::tests::track;
        use std::num::NonZero;

        struct SilentLoader;
        impl Loader for SilentLoader {
            fn load(&self, _: Track, _: Option<Session>) -> crate::audio::loader::LoadFuture {
                Box::pin(async {
                    let one = NonZero::new(1).unwrap();
                    let source = rodio::buffer::SamplesBuffer::new(one, NonZero::new(8000).unwrap(), vec![0.0; 4]);
                    Ok(Loaded { source: Box::new(source), keep: None })
                })
            }
        }
        let out = FakeOutput::default();
        let opened = out.clone();
        let deps = Deps {
            loader: Arc::new(SilentLoader),
            open_output: Arc::new(move || Ok(Box::new(opened.clone()) as Box<dyn Output>)),
            youtube: Arc::new(FakeYouTube { radio: Some(vec![track("t0"), track("r1"), track("r2")]), ..Default::default() }),
            ..test_deps(|| Ok(fake_session()))
        };
        let rt = tokio::runtime::Runtime::new().unwrap();
        let core = spawn(rt.handle(), deps, Box::new(|| {}));
        assert_eq!(next(&core), Event::SignedIn);
        core.commands.send(Command::PlayList { tracks: vec![track("t0")], start: 0 }).unwrap();

        let wait_for = |what: &str, check: &dyn Fn() -> bool| {
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            while !check() {
                assert!(std::time::Instant::now() < deadline, "timed out waiting for {what}");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        // t0 plays, radio arrives and r1 is appended behind it.
        wait_for("r1 queued", &|| out.0.lock().unwrap().queued.len() == 2);
        out.finish_current();
        wait_for("r1 playing", &|| {
            core.playback.lock().unwrap().current.as_ref().is_some_and(|t| t.video_id == "r1")
        });
        let upcoming: Vec<String> = core.playback.lock().unwrap().upcoming.iter().map(|(_, t)| t.video_id.clone()).collect();
        assert_eq!(upcoming, vec!["r2"]);
    }

    #[test]
    fn opening_a_list_reports_it_and_prepares_its_first_five_tracks() {
        use crate::audio::queue::tests::track;
        let mut items: Vec<Track> = (0..8).map(|i| track(&format!("t{i}"))).collect();
        items[1].available = false;
        let page = Page { items, continuation: Some("next".into()) };
        let prepared: Arc<Mutex<Vec<String>>> = Arc::default();
        let seen = prepared.clone();
        let deps = Deps {
            youtube: Arc::new(FakeYouTube { tracks: Some(page.clone()), ..Default::default() }),
            prepare: Arc::new(move |ids, _| seen.lock().unwrap().extend(ids)),
            ..test_deps(|| Ok(fake_session()))
        };
        let rt = tokio::runtime::Runtime::new().unwrap();
        let core = spawn(rt.handle(), deps, Box::new(|| {}));
        assert_eq!(next(&core), Event::SignedIn);
        core.commands.send(Command::LoadTracks { key: ListKey::Liked, continuation: None }).unwrap();
        assert_eq!(next(&core), Event::Tracks { key: ListKey::Liked, page: Ok(page), appended: false });
        assert_eq!(*prepared.lock().unwrap(), vec!["t0", "t2", "t3", "t4", "t5"]);
    }

    #[test]
    fn a_like_that_goes_through_is_recorded_and_one_that_fails_is_not() {
        use crate::audio::queue::tests::track;
        for (answer, expect_ok) in [(Some(()), true), (None, false)] {
            let recorded: Arc<Mutex<Vec<(String, bool)>>> = Arc::default();
            let seen = recorded.clone();
            let deps = Deps {
                youtube: Arc::new(FakeYouTube { liked: answer, ..Default::default() }),
                record_like: Arc::new(move |t, liked| seen.lock().unwrap().push((t.video_id.clone(), liked))),
                ..test_deps(|| Ok(fake_session()))
            };
            let rt = tokio::runtime::Runtime::new().unwrap();
            let core = spawn(rt.handle(), deps, Box::new(|| {}));
            next(&core);
            core.commands.send(Command::SetLiked { track: track("s"), liked: true }).unwrap();
            assert!(matches!(next(&core), Event::Liked { liked: true, result, .. } if result.is_ok() == expect_ok));
            let expected = if expect_ok { vec![("s".to_string(), true)] } else { vec![] };
            assert_eq!(*recorded.lock().unwrap(), expected);
        }
    }

    #[test]
    fn tracks_after_the_next_one_are_prepared() {
        use crate::audio::queue::tests::track;
        let mut gone = track("x");
        gone.available = false;
        let upcoming = [track("next"), track("a"), gone, track("b"), track("c"), track("d"), track("e")];
        let snapshot = Snapshot { upcoming: upcoming.into_iter().enumerate().collect(), ..Default::default() };
        assert_eq!(ahead(&snapshot), vec!["a", "b", "c", "d"]);
    }

    #[test]
    fn generated_playlists_hold_no_liked_song_and_are_stored() {
        use crate::audio::queue::tests::track;
        let liked: Vec<Track> = (0..6).map(|i| track(&format!("l{i}"))).collect();
        let mut radio = vec![track("l0"), track("l1")];
        radio.extend((0..40).map(|i| track(&format!("n{i}"))));
        let stored: Arc<Mutex<usize>> = Arc::default();
        let seen = stored.clone();
        let deps = Deps {
            youtube: Arc::new(FakeYouTube {
                tracks: Some(Page { items: liked, continuation: None }),
                radio: Some(radio),
                ..Default::default()
            }),
            store_generated: Arc::new(move |p| *seen.lock().unwrap() = p.len()),
            ..test_deps(|| Ok(fake_session()))
        };
        let rt = tokio::runtime::Runtime::new().unwrap();
        let core = spawn(rt.handle(), deps, Box::new(|| {}));
        next(&core);
        core.commands.send(Command::GeneratePlaylists).unwrap();
        let Event::Generated(Ok(playlists)) = next(&core) else { panic!("expected generated playlists") };
        assert!(!playlists.is_empty());
        let all: Vec<&str> = playlists.iter().flat_map(|p| &p.tracks).map(|t| t.video_id.as_str()).collect();
        assert!(all.iter().all(|id| id.starts_with('n')), "{all:?}");
        let unique: HashSet<&str> = all.iter().copied().collect();
        assert_eq!(unique.len(), all.len());
        assert_eq!(*stored.lock().unwrap(), playlists.len());
    }

    #[test]
    fn home_shelves_reach_the_panel() {
        let shelf = Shelf { title: "Mixed for you".into(), playlists: vec![] };
        let youtube = FakeYouTube { home: Some(vec![shelf.clone()]), ..Default::default() };
        let deps = Deps { youtube: Arc::new(youtube), ..test_deps(|| Ok(fake_session())) };
        let rt = tokio::runtime::Runtime::new().unwrap();
        let core = spawn(rt.handle(), deps, Box::new(|| {}));
        next(&core);
        core.commands.send(Command::LoadHome).unwrap();
        assert!(matches!(next(&core), Event::Home(Ok(shelves)) if shelves == vec![shelf]));
    }

    #[test]
    fn library_errors_reach_the_panel() {
        let (_rt, core) = start(|| Ok(fake_session()));
        next(&core);
        core.commands.send(Command::LoadLibrary).unwrap();
        assert!(matches!(next(&core), Event::Library(Err(message)) if message.contains("not set in this test")));
    }

    #[test]
    fn ping_round_trips_to_pong() {
        let (_rt, core) = start(|| Ok(fake_session()));
        assert_eq!(next(&core), Event::SignedIn);
        core.commands.send(Command::Ping).unwrap();
        assert_eq!(next(&core), Event::Pong);
    }

    #[test]
    fn startup_without_a_chosen_browser_asks_quietly() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let mut deps = test_deps(|| panic!("no browser to read"));
        deps.browser = None;
        let core = spawn(rt.handle(), deps, Box::new(|| {}));
        assert_eq!(next(&core), Event::SignedOut(None));
    }

    #[test]
    fn a_browser_without_youtube_says_why() {
        let (_rt, core) = start(|| Err(SessionError::NoYoutubeSession(Browser::Chrome)));
        assert_eq!(next(&core), Event::SignedOut(Some(SessionError::NoYoutubeSession(Browser::Chrome).to_string())));
    }

    #[test]
    fn a_refused_browser_asks_for_disk_access() {
        let (_rt, core) = start(|| Err(SessionError::PrivacyBlocked(Browser::Chrome)));
        assert_eq!(next(&core), Event::NeedsDiskAccess(Browser::Chrome));
    }

    #[test]
    fn choosing_a_browser_remembers_it_and_signing_out_forgets_it() {
        let chosen: Arc<Mutex<Vec<Option<Browser>>>> = Arc::default();
        let log = chosen.clone();
        let read: Arc<Mutex<Vec<Browser>>> = Arc::default();
        let reads = read.clone();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let mut deps = test_deps(|| unreachable!());
        deps.browser = None;
        deps.read_session = Arc::new(move |browser| {
            reads.lock().unwrap().push(browser);
            Ok(fake_session())
        });
        deps.choose_browser = Arc::new(move |browser| log.lock().unwrap().push(browser));
        let core = spawn(rt.handle(), deps, Box::new(|| {}));
        assert_eq!(next(&core), Event::SignedOut(None));
        core.commands.send(Command::SignIn(Browser::Safari)).unwrap();
        assert_eq!(next(&core), Event::SignedIn);
        core.commands.send(Command::SignOut).unwrap();
        assert_eq!(next(&core), Event::SignedOut(None));
        assert_eq!(*chosen.lock().unwrap(), vec![Some(Browser::Safari), None]);
        assert_eq!(*read.lock().unwrap(), vec![Browser::Safari]);
    }

    fn core_with(reader: impl Fn() -> Result<Session, SessionError> + Send + Sync + 'static) -> (Core, std_mpsc::Receiver<Event>) {
        let (tx, rx) = std_mpsc::channel();
        let (internal, _) = mpsc::unbounded_channel();
        let mut core = Core::new(test_deps(reader), tx, Box::new(|| {}), internal);
        core.session = Some(fake_session());
        (core, rx)
    }

    #[tokio::test]
    async fn signed_out_call_rereads_session_once_and_succeeds() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let reads = Arc::new(AtomicUsize::new(0));
        let r = reads.clone();
        let (mut core, events) = core_with(move || {
            r.fetch_add(1, Ordering::SeqCst);
            Ok(fake_session())
        });
        let calls = AtomicUsize::new(0);
        let result = core
            .with_session(|_| {
                let n = calls.fetch_add(1, Ordering::SeqCst);
                async move { if n == 0 { Err(YtmError::SignedOut) } else { Ok(42) } }
            })
            .await;
        assert_eq!(result, Ok(42));
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        assert!(events.try_recv().is_err());
    }

    #[tokio::test]
    async fn signed_out_twice_drops_session_and_tells_ui() {
        let (mut core, events) = core_with(|| Ok(fake_session()));
        let result: Result<(), _> = core.with_session(|_| async { Err(YtmError::SignedOut) }).await;
        assert_eq!(result, Err(YtmError::SignedOut));
        assert!(core.session.is_none());
        assert_eq!(events.try_recv().unwrap(), Event::SignedOut(Some(session_ended().into())));
    }

    #[tokio::test]
    async fn a_locked_keychain_on_re_read_keeps_the_session() {
        let (mut core, events) = core_with(|| Err(SessionError::AccessDenied(Browser::Chrome)));
        let result: Result<(), _> = core.with_session(|_| async { Err(YtmError::SignedOut) }).await;
        assert_eq!(result, Err(YtmError::SignedOut));
        assert!(core.session.is_some());
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn a_rejection_of_an_older_session_keeps_a_new_sign_in() {
        let (mut core, events) = core_with(|| Ok(fake_session()));
        core.session = crate::session::Session::new(vec![crate::session::SessionCookie {
            domain: ".youtube.com".into(),
            path: "/".into(),
            secure: true,
            expires: None,
            name: "SAPISID".into(),
            value: "new".into(),
        }]);
        core.apply_session(SessionUpdate::Ended(fake_session()));
        assert!(core.session.is_some());
        assert!(events.try_recv().is_err());
    }

    #[tokio::test]
    async fn other_errors_are_not_retried() {
        let (mut core, events) = core_with(|| panic!("must not re-read the session"));
        let result: Result<(), _> = core.with_session(|_| async { Err(YtmError::Http(500, String::new())) }).await;
        assert_eq!(result, Err(YtmError::Http(500, String::new())));
        assert!(core.session.is_some());
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn a_denied_keychain_is_reported_at_startup() {
        let (_rt, core) = start(|| Err(SessionError::AccessDenied(Browser::Chrome)));
        assert_eq!(next(&core), Event::SignedOut(Some(SessionError::AccessDenied(Browser::Chrome).to_string())));
    }
}
