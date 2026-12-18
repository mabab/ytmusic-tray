//! Debug builds only: `YTMUSIC_DEMO=queue|playlists|likes|podcasts` starts the panel open on that
//! tab with invented songs, drawn covers and silent playback, for README screenshots. It reads no
//! kept sign-in, makes no network calls and writes nothing.

use std::num::NonZero;
use std::sync::Arc;
use std::time::Duration;

use rodio::Source;

use crate::audio::loader::{LoadFuture, Loader};
use crate::audio::player::Loaded;
use crate::core::youtube::{YouTube, YtFuture};
use crate::core::{Deps, Generated, ListKey};
use crate::session::{Session, SessionCookie};
use crate::ytm::{Page, Playlist, Shelf, Track};

/// The tab asked for, or `None` outside demo mode.
pub fn requested_tab() -> Option<String> {
    if !cfg!(debug_assertions) {
        return None;
    }
    std::env::var("YTMUSIC_DEMO").ok()
}

const COVERS: usize = 16;

fn cover(index: usize) -> String {
    format!("bytes://demo/cover-{}.png", index % COVERS)
}

/// Registers the drawn covers with egui under the `bytes://demo/…` names the demo data uses.
pub fn register_covers(ctx: &egui::Context) {
    for index in 0..COVERS {
        ctx.include_bytes(cover(index), draw_cover(index));
    }
}

/// A soft two-colour gradient with a light circle, different for every index.
fn draw_cover(index: usize) -> Vec<u8> {
    const SIZE: u32 = 400;
    let hue = index as f32 / COVERS as f32;
    let a = hsv(hue, 0.65, 0.95);
    let b = hsv((hue + 0.18) % 1.0, 0.75, 0.45);
    let (cx, cy) = (0.3 + 0.4 * ((index * 7 % 5) as f32 / 4.0), 0.35 + 0.3 * ((index * 3 % 4) as f32 / 3.0));
    let image = image::RgbImage::from_fn(SIZE, SIZE, |x, y| {
        let (u, v) = (x as f32 / SIZE as f32, y as f32 / SIZE as f32);
        let t = (u * 0.4 + v * 0.6).clamp(0.0, 1.0);
        let mut px = [0.0f32; 3];
        for c in 0..3 {
            px[c] = a[c] * (1.0 - t) + b[c] * t;
        }
        let d = ((u - cx).powi(2) + (v - cy).powi(2)).sqrt();
        let glow = (1.0 - (d / 0.28)).clamp(0.0, 1.0).powf(1.6) * 0.55;
        image::Rgb(px.map(|c| ((c + (1.0 - c) * glow) * 255.0) as u8))
    });
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).expect("png encodes");
    out.into_inner()
}

fn hsv(h: f32, s: f32, v: f32) -> [f32; 3] {
    let i = (h * 6.0).floor();
    let f = h * 6.0 - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - f * s), v * (1.0 - (1.0 - f) * s));
    match i as i32 % 6 {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    }
}

const SONGS: [(&str, &str, &str, u64); 24] = [
    ("Ніч на Подолі", "Kyiv Tape Club", "Вечірні записи", 214),
    ("Glass Harbor", "Lumen Drift", "Tidal Lights", 198),
    ("Тепло", "Сонячний Бриз", "Липень", 187),
    ("Paper Lanterns", "Morrow & Vale", "Paper Lanterns", 241),
    ("Northbound", "Ivy Kestrel", "Compass", 176),
    ("Каштани", "Kyiv Tape Club", "Вечірні записи", 203),
    ("Slow Orbit", "Lumen Drift", "Tidal Lights", 265),
    ("Velvet Static", "The Quiet Arcade", "Neon Rain", 222),
    ("Дощ у Львові", "Марта Лісова", "Бруківка", 195),
    ("Saltwater Hymn", "Morrow & Vale", "Paper Lanterns", 233),
    ("Midnight Ferry", "Glass Harbor Collective", "Crossings", 254),
    ("Лелеки", "Сонячний Бриз", "Липень", 181),
    ("Copper Sky", "Ivy Kestrel", "Compass", 209),
    ("Ambergris", "The Quiet Arcade", "Neon Rain", 247),
    ("Острів", "Марта Лісова", "Бруківка", 228),
    ("Small Hours", "Northbound Bees", "Hive", 192),
    ("Kite Season", "Lumen Drift", "Tidal Lights", 201),
    ("Вежі", "Kyiv Tape Club", "Нічні трамваї", 236),
    ("Polaroid Summer", "Morrow & Vale", "Polaroid Summer", 189),
    ("Hollow Pines", "Northbound Bees", "Hive", 218),
    ("Сіль і мед", "Марта Лісова", "Бруківка", 207),
    ("Afterglow Drive", "Glass Harbor Collective", "Crossings", 244),
    ("Ліхтарі", "Сонячний Бриз", "Липень", 199),
    ("Echo Valley", "The Quiet Arcade", "Neon Rain", 230),
];

fn song(index: usize) -> Track {
    let (title, artists, album, secs) = SONGS[index % SONGS.len()];
    Track {
        video_id: format!("demo{index:04}"),
        title: title.into(),
        artists: artists.into(),
        album: Some(album.into()),
        duration: Some(Duration::from_secs(secs)),
        thumbnail: Some(cover(index)),
        available: true,
        liked: false,
    }
}

fn songs(start: usize, count: usize) -> Vec<Track> {
    (start..start + count).map(song).collect()
}

const EPISODES: [(&str, &str, u64); 6] = [
    ("Як звучить місто вночі", "Подкаст «Тиха година»", 2_940),
    ("Interview: building a home studio", "Late Signal", 3_480),
    ("Чому ми любимо вінілові платівки", "Подкаст «Тиха година»", 2_610),
    ("The history of the mixtape", "Late Signal", 4_020),
    ("Музика для роботи і зосередження", "Звукова кімната", 1_980),
    ("Field recordings from the coast", "Late Signal", 3_150),
];

fn episodes() -> Vec<Track> {
    EPISODES
        .iter()
        .enumerate()
        .map(|(index, (title, show, secs))| Track {
            video_id: format!("ep{index:04}"),
            title: (*title).into(),
            artists: (*show).into(),
            album: None,
            duration: Some(Duration::from_secs(*secs)),
            thumbnail: Some(cover(index * 5 + 3)),
            available: true,
            liked: false,
        })
        .collect()
}

fn playlist(id: &str, title: &str, subtitle: &str, cover_index: usize, podcast: bool) -> Playlist {
    Playlist { id: id.into(), title: title.into(), subtitle: subtitle.into(), thumbnail: Some(cover(cover_index)), podcast }
}

/// Three playlists for the "Згенеровано для вас" section.
pub fn generated() -> Vec<Generated> {
    vec![
        Generated { title: "Схоже на Lumen Drift, Ivy Kestrel".into(), tracks: songs(1, 25) },
        Generated { title: "Схоже на Kyiv Tape Club, Марта Лісова".into(), tracks: songs(8, 25) },
        Generated { title: "Схоже на Morrow & Vale".into(), tracks: songs(15, 25) },
    ]
}

/// The tracks the demo starts playing: the first one plays, the rest form the queue.
pub fn queue() -> Vec<Track> {
    songs(0, 18)
}

struct DemoYouTube;

impl YouTube for DemoYouTube {
    fn library(&self, _: Session) -> YtFuture<Vec<Playlist>> {
        Box::pin(async {
            Ok(vec![
                playlist("VLdemo-road", "У дорогу", "Плейлист · 32 пісні", 4, false),
                playlist("VLdemo-focus", "Для роботи", "Плейлист · 48 пісень", 9, false),
                playlist("VLdemo-new", "Нові епізоди", "Автоматичний плейлист", 13, true),
                playlist("VLdemo-later", "Епізоди на потім", "Автоматичний плейлист", 6, true),
            ])
        })
    }

    fn home(&self, _: Session) -> YtFuture<Vec<Shelf>> {
        Box::pin(async {
            Ok(vec![
                Shelf {
                    title: "Мікси для вас".into(),
                    playlists: vec![
                        playlist("VLdemo-mix1", "Мій мікс 1", "Lumen Drift, Ivy Kestrel та інші", 2, false),
                        playlist("VLdemo-mix2", "Мій мікс 2", "Kyiv Tape Club, Марта Лісова та інші", 7, false),
                        playlist("VLdemo-mix3", "Мій мікс 3", "The Quiet Arcade, Northbound Bees та інші", 11, false),
                    ],
                },
                Shelf {
                    title: "Настрій".into(),
                    playlists: vec![
                        playlist("VLdemo-calm", "Спокійний вечір", "Плейлист", 14, false),
                        playlist("VLdemo-drive", "Нічна дорога", "Плейлист", 5, false),
                    ],
                },
            ])
        })
    }

    fn tracks(&self, key: ListKey, _: Option<String>, _: Session) -> YtFuture<Page<Track>> {
        let items = match key {
            ListKey::Liked => songs(0, 20).into_iter().map(|t| Track { liked: true, ..t }).collect(),
            ListKey::Playlist(id) if id.starts_with("VLdemo-new") || id.starts_with("VLdemo-later") => episodes(),
            ListKey::Playlist(_) => songs(5, 22),
            ListKey::Generated(_) => Vec::new(),
            ListKey::Search(_) => songs(10, 8),
        };
        Box::pin(async move { Ok(Page { items, continuation: None }) })
    }

    fn radio(&self, _: String, _: Session) -> YtFuture<Vec<Track>> {
        Box::pin(async { Ok(songs(12, 12)) })
    }

    fn set_liked(&self, _: String, _: bool, _: Session) -> YtFuture<()> {
        Box::pin(async { Ok(()) })
    }
}

/// Silence as long as the track, so the player runs as it would with music.
struct SilentLoader;

impl Loader for SilentLoader {
    fn load(&self, track: Track, _: Option<Session>) -> LoadFuture {
        let length = track.duration.unwrap_or(Duration::from_secs(200));
        Box::pin(async move {
            let silence = rodio::source::Zero::new(NonZero::new(2).unwrap(), NonZero::new(48_000).unwrap());
            Ok(Loaded { source: Box::new(silence.take_duration(length)), keep: None })
        })
    }
}

pub fn deps(live: Deps) -> Deps {
    let session = Session::new(vec![SessionCookie {
        domain: ".youtube.com".into(),
        path: "/".into(),
        secure: true,
        expires: None,
        name: "SAPISID".into(),
        value: "demo".into(),
    }])
    .expect("the demo session has a SAPISID");
    Deps {
        read_session: Arc::new(move |_| Ok(session.clone())),
        browser: Some(crate::session::Browser::Chrome),
        choose_browser: Arc::new(|_| {}),
        loader: Arc::new(SilentLoader),
        youtube: Arc::new(DemoYouTube),
        prepare: Arc::new(|_, _| {}),
        record_like: Arc::new(|_, _| {}),
        store_generated: Arc::new(|_| {}),
        ..live
    }
}

/// Writes an egui frame as a PNG, keeping the transparent rounded corners.
pub fn save_shot(image: &egui::ColorImage, path: &std::path::Path) {
    let [width, height] = image.resolution();
    let pixels: Vec<u8> = image.pixels().iter().flat_map(|p| p.to_srgba_unmultiplied()).collect();
    let Some(buffer) = image::RgbaImage::from_raw(width as u32, height as u32, pixels) else { return };
    if let Err(error) = buffer.save(path) {
        eprintln!("could not save the demo screenshot: {error}");
    }
}
