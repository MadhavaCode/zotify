//! Cover art (Images.kt + Coil): fetched through the signed-in client, kept on disk in
//! ~/.cache/zotify-desktop/images (≤ 150 MB, the raw server bytes), decoded on a worker straight
//! to the size it's drawn at, and a few screens' worth kept in memory (≤ 16 MB) while the window
//! is open. A cover that takes a moment to arrive fades in over 220 ms, as Coil's crossfade
//! did; one that's there almost at once (from the disk) just shows.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::SystemTime;

use sha2::{Digest, Sha256};
use tiny_skia::{IntSize, Pixmap};
use zotify_core::data::api;
use zotify_core::data::credentials::Credentials;
use zotify_core::dirs;
use zrt::rt::{self, Priority};
use zui::anim::{Anim, Easing, Spec};
use zui::modifier::{Align, Modifier};
use zui::paint::Image;
use zui::tree::ContentScale;
use zui::ui::Ui;

use crate::ui::reveal::Hold;

/// Decoded covers kept for quick redraws.
const MEMORY_BYTES: usize = 16 * 1024 * 1024;
/// Raw covers kept on disk (Coil's limit in the Kotlin app).
const DISK_BYTES: u64 = 150 * 1024 * 1024;
/// Largest cover accepted from the server.
const MAX_DOWNLOAD: u64 = 16 * 1024 * 1024;
/// A cover that couldn't load is tried again after this long (when it's still wanted).
const RETRY_MS: i64 = 10_000;
/// Coil's crossfade.
const CROSSFADE_MS: i32 = 220;
/// A cover ready this soon after it was asked for shows without the crossfade: it looks as if
/// it was always there (a fade would only make a quick load look slow).
const INSTANT_MS: i64 = 100;

type Key = (String, u32, u32);

struct Entry {
    image: Rc<Image>,
    bytes: usize,
    used: u64,
    /// Held by a picture that changes in place ([Images::hold]): once it holds others, this
    /// one goes at the next [Images::trim].
    slotted: bool,
}

pub struct Images {
    agent: ureq::Agent,
    credentials: Rc<dyn Fn() -> Option<Credentials>>,
    memory: RefCell<HashMap<Key, Entry>>,
    memory_bytes: Cell<usize>,
    clock: Cell<u64>,
    /// [clock] when the window's last build began: covers used since are on the page shown.
    build_mark: Cell<u64>,
    /// Covers on their way; a newly opened window waits for those on screen before it shows.
    loading: RefCell<HashMap<Key, Option<Hold>>>,
    failed: RefCell<HashMap<Key, i64>>,
    /// Bumped when the memory is let go (window closed): loads started before are dropped.
    generation: Cell<u64>,
    /// Pictures that change in place (the Now playing cover), each with the covers it shows
    /// and may show next.
    slots: RefCell<HashMap<u64, Vec<Key>>>,
    next_slot: Cell<u64>,
}

impl Images {
    pub fn new(agent: ureq::Agent, credentials: impl Fn() -> Option<Credentials> + 'static) -> Rc<Images> {
        Rc::new(Images {
            agent,
            credentials: Rc::new(credentials),
            memory: RefCell::new(HashMap::new()),
            memory_bytes: Cell::new(0),
            clock: Cell::new(0),
            build_mark: Cell::new(0),
            loading: RefCell::new(HashMap::new()),
            failed: RefCell::new(HashMap::new()),
            generation: Cell::new(0),
            slots: RefCell::new(HashMap::new()),
            next_slot: Cell::new(0),
        })
    }

    /// The cover at [url] decoded to w×h, if it's in memory.
    pub fn cached(&self, url: &str, w: u32, h: u32) -> Option<Rc<Image>> {
        let key = (url.to_string(), w, h);
        let mut memory = self.memory.borrow_mut();
        let entry = memory.get_mut(&key)?;
        let t = self.clock.get() + 1;
        self.clock.set(t);
        entry.used = t;
        Some(entry.image.clone())
    }

    /// Starts loading [url] at w×h (once; a failure waits a while before trying again).
    /// [on_screen]: a newly opened window waits for it, if it's on the disk (a few ms away; one
    /// the server must send fades in when it comes).
    pub fn load(self: &Rc<Self>, url: &str, w: u32, h: u32, on_screen: bool) {
        let key: Key = (url.to_string(), w, h);
        if self.loading.borrow().contains_key(&key) || self.memory.borrow().contains_key(&key) {
            return;
        }
        if let Some(at) = self.failed.borrow().get(&key)
            && rt::elapsed_ms() - at < RETRY_MS
        {
            return;
        }
        let on_disk = disk_file(&key.0).exists();
        let hold = (on_screen && on_disk).then(Hold::new);
        self.loading.borrow_mut().insert(key.clone(), hold);
        let credentials = (self.credentials)();
        let agent = self.agent.clone();
        let me = Rc::downgrade(self);
        let generation = self.generation.get();
        let url = key.0.clone();
        rt::spawn(async move {
            let priority = match (on_disk, on_screen) {
                (true, true) => Priority::Covers,
                (true, false) => Priority::CoversAhead,
                (false, true) => Priority::Downloads,
                (false, false) => Priority::DownloadsAhead,
            };
            let pixmap = rt::blocking(priority, move || fetch_and_decode(&agent, credentials.as_ref(), &url, w, h)).await;
            let Some(me) = me.upgrade() else { return };
            if me.generation.get() != generation {
                return;
            }
            // Dropped after the cover is in memory, so the frame that shows it is the one the
            // window waits for.
            let _hold = me.loading.borrow_mut().remove(&key);
            match pixmap {
                Some(pixmap) => {
                    me.failed.borrow_mut().remove(&key);
                    me.insert(key, Image::new(pixmap));
                    zui::request_frame();
                }
                None => {
                    me.failed.borrow_mut().insert(key, rt::elapsed_ms());
                }
            }
        });
    }

    fn insert(&self, key: Key, image: Rc<Image>) {
        let bytes = (image.width() * image.height() * 4) as usize;
        let t = self.clock.get() + 1;
        self.clock.set(t);
        let slotted = self.slots.borrow().values().any(|keys| keys.contains(&key));
        let mut memory = self.memory.borrow_mut();
        if let Some(old) = memory.insert(key, Entry { image, bytes, used: t, slotted }) {
            self.memory_bytes.set(self.memory_bytes.get() - old.bytes);
        }
        self.memory_bytes.set(self.memory_bytes.get() + bytes);
        while self.memory_bytes.get() > MEMORY_BYTES && memory.len() > 1 {
            let Some(oldest) = memory.iter().min_by_key(|(_, e)| e.used).map(|(k, _)| k.clone()) else {
                break;
            };
            if let Some(gone) = memory.remove(&oldest) {
                self.memory_bytes.set(self.memory_bytes.get() - gone.bytes);
            }
        }
    }

    /// The whole cover scaled to fit inside w×h, not cropped (Coil's `.size(n)`): for the accent.
    pub async fn decode_fit_now(&self, url: &str, w: u32, h: u32) -> Option<Pixmap> {
        let credentials = (self.credentials)();
        let agent = self.agent.clone();
        let url = url.to_string();
        rt::blocking(Priority::Covers, move || {
            let bytes = fetch(&agent, credentials.as_ref(), &url)?;
            let (sw, sh) = image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format().ok()?.into_dimensions().ok()?;
            let scale = (w as f32 / sw as f32).min(h as f32 / sh as f32);
            let fw = ((sw as f32 * scale).round() as u32).clamp(1, w);
            let fh = ((sh as f32 * scale).round() as u32).clamp(1, h);
            decode(&bytes, fw, fh)
        })
        .await
    }

    /// Puts covers on the disk ahead of need (no decoding, nothing in memory), quietly, after
    /// everything else: e.g. the albums Home will show next time.
    pub fn prefetch(&self, urls: Vec<String>) {
        let credentials = (self.credentials)();
        let agent = self.agent.clone();
        rt::run_in_background(Priority::Background, move || {
            for url in urls {
                if !disk_file(&url).exists() {
                    let _ = fetch(&agent, credentials.as_ref(), &url);
                }
            }
        });
    }

    /// A new place for a picture that changes in place ([hold]).
    fn new_slot(&self) -> u64 {
        let slot = self.next_slot.get() + 1;
        self.next_slot.set(slot);
        slot
    }

    /// The picture at [slot] shows, or may show next, the covers [keys] (at its size).
    fn hold(&self, slot: u64, keys: Vec<Key>) {
        let mut slots = self.slots.borrow_mut();
        if slots.get(&slot) == Some(&keys) {
            return;
        }
        let mut memory = self.memory.borrow_mut();
        for key in &keys {
            if let Some(entry) = memory.get_mut(key) {
                entry.slotted = true;
            }
        }
        slots.insert(slot, keys);
    }

    /// The picture at [slot] is gone.
    fn let_go(&self, slot: u64) {
        self.slots.borrow_mut().remove(&slot);
    }

    /// The window went quiet: covers that pictures changing in place held before and don't
    /// now go (the Now playing cover of songs played a while ago: each new song decodes one,
    /// and nothing else shows them at that size), unless something on screen still draws
    /// them. Other covers stay (up to [MEMORY_BYTES]), for scrolling back.
    pub fn trim(&self) {
        let slots = self.slots.borrow();
        let mut memory = self.memory.borrow_mut();
        let mut freed = 0;
        memory.retain(|key, entry| {
            let keep = !entry.slotted || Rc::strong_count(&entry.image) > 1 || slots.values().any(|keys| keys.contains(key));
            if !keep {
                freed += entry.bytes;
            }
            keep
        });
        self.memory_bytes.set(self.memory_bytes.get() - freed);
    }

    /// The window's content is being built (each cover it shows is asked for again).
    pub fn begin_build(&self) {
        self.build_mark.set(self.clock.get());
    }

    /// The window has been quiet a while: only the covers the page shown uses (or decoded
    /// since it was built, read-ahead included), pictures hold, or pictures changing in place
    /// may show next stay. Pages left behind decode theirs again from the disk when they come
    /// back (a few ms: shown without a fade).
    pub fn settle(&self) {
        let mark = self.build_mark.get();
        let slots = self.slots.borrow();
        let mut memory = self.memory.borrow_mut();
        let mut freed = 0;
        memory.retain(|key, entry| {
            let keep = entry.used > mark || Rc::strong_count(&entry.image) > 1 || slots.values().any(|keys| keys.contains(key));
            if !keep {
                freed += entry.bytes;
            }
            keep
        });
        self.memory_bytes.set(self.memory_bytes.get() - freed);
    }

    /// Bytes of decoded covers kept in memory.
    pub fn memory_bytes(&self) -> usize {
        self.memory_bytes.get()
    }

    /// The window closed: decoded covers go (the disk cache stays).
    pub fn release(&self) {
        self.memory.borrow_mut().clear();
        self.memory_bytes.set(0);
        self.loading.borrow_mut().clear();
        self.failed.borrow_mut().clear();
        self.generation.set(self.generation.get() + 1);
    }
}

fn disk_dir() -> PathBuf {
    let dir = dirs::cache().join("images");
    let _ = fs::create_dir_all(&dir);
    dir
}

/// Whether the cover at [url] is on the disk (shows within a few ms).
pub fn on_disk(url: &str) -> bool {
    disk_file(url).exists()
}

/// The file a cover is kept in: named by its address, which carries no sign-in (the
/// placeholder host; auth is added per request).
fn disk_file(url: &str) -> PathBuf {
    let digest = Sha256::digest(url.as_bytes());
    disk_dir().join(format!("{}.img", api::hex(&digest)))
}

/// On a worker: the cover's bytes (disk, else the server), decoded and cropped to w×h.
fn fetch_and_decode(agent: &ureq::Agent, credentials: Option<&Credentials>, url: &str, w: u32, h: u32) -> Option<Pixmap> {
    decode(&fetch(agent, credentials, url)?, w, h)
}

/// On a worker: the cover's bytes, from the disk cache, else the server (then kept on disk).
fn fetch(agent: &ureq::Agent, credentials: Option<&Credentials>, url: &str) -> Option<Vec<u8>> {
    let file = disk_file(url);
    let bytes = match fs::read(&file) {
        Ok(bytes) if !bytes.is_empty() => {
            if let Ok(f) = fs::File::options().append(true).open(&file) {
                let _ = f.set_modified(SystemTime::now());
            }
            bytes
        }
        _ => {
            let bytes = download(agent, credentials?, url)?;
            if dirs::write_atomic(&file, &bytes).is_ok() {
                trim_disk();
            }
            bytes
        }
    };
    Some(bytes)
}

fn download(agent: &ureq::Agent, credentials: &Credentials, url: &str) -> Option<Vec<u8>> {
    if zotify_core::data::network::network_problem(&credentials.host()).is_some() {
        return None;
    }
    let signed = api::sign(url, credentials)?;
    let mut response = agent.get(&signed).call().ok()?;
    let is_image = response.headers().get("content-type").and_then(|v| v.to_str().ok()).map(|t| t.starts_with("image/")).unwrap_or(true);
    if !is_image {
        return None;
    }
    response.body_mut().with_config().limit(MAX_DOWNLOAD).read_to_vec().ok().filter(|b| !b.is_empty())
}

/// Decodes [bytes], crops the middle to w:h (ContentScale.Crop) and scales it to w×h,
/// premultiplied for drawing.
pub fn decode(bytes: &[u8], w: u32, h: u32) -> Option<Pixmap> {
    use fast_image_resize::images::Image as FrImage;
    use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
    if w == 0 || h == 0 {
        return None;
    }
    let decoded = image::load_from_memory(bytes).ok()?.into_rgba8();
    let (sw, sh) = decoded.dimensions();
    let src = FrImage::from_vec_u8(sw, sh, decoded.into_raw(), PixelType::U8x4).ok()?;
    let mut dst = FrImage::new(w, h, PixelType::U8x4);
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::CatmullRom)).fit_into_destination(Some((0.5, 0.5)));
    Resizer::new().resize(&src, &mut dst, &options).ok()?;
    let mut data = dst.into_vec();
    for px in data.as_chunks_mut::<4>().0 {
        let a = px[3] as u32;
        if a < 255 {
            px[0] = ((px[0] as u32 * a + 127) / 255) as u8;
            px[1] = ((px[1] as u32 * a + 127) / 255) as u8;
            px[2] = ((px[2] as u32 * a + 127) / 255) as u8;
        }
    }
    Pixmap::from_vec(data, IntSize::from_wh(w, h)?)
}

/// Keeps the disk cache under its limit: the least recently used covers go first.
fn trim_disk() {
    let Ok(entries) = fs::read_dir(disk_dir()) else {
        return;
    };
    let mut files: Vec<(PathBuf, u64, SystemTime)> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            meta.is_file().then(|| (e.path(), meta.len(), meta.modified().unwrap_or(SystemTime::UNIX_EPOCH)))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    if total <= DISK_BYTES {
        return;
    }
    files.sort_by_key(|f| f.2);
    for (path, len, _) in files {
        if total <= DISK_BYTES * 9 / 10 {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total -= len;
        }
    }
}

struct Shown {
    url: RefCell<String>,
    /// When the cover now wanted was first asked for (ms).
    asked_at: Cell<i64>,
    alpha: Rc<Anim>,
    job: RefCell<Option<rt::Job>>,
    /// For a picture that changes in place (it has covers [ahead]): its place among them.
    slot: Option<(u64, std::rc::Weak<Images>)>,
}

impl Drop for Shown {
    fn drop(&mut self) {
        if let Some((slot, images)) = &self.slot
            && let Some(images) = images.upgrade()
        {
            images.let_go(*slot);
        }
    }
}

/// AsyncImage(model = url, contentScale = Crop) filling [modifier]'s size; nothing is drawn
/// until the picture is ready.
/// [ahead]: pictures that may replace it, decoded at the same size after it, quietly, so they
/// show at once when they do.
#[track_caller]
pub fn async_image(ui: &mut Ui, images: &Rc<Images>, url: Option<&str>, ahead: &[String], modifier: Modifier) {
    let ahead = ahead.to_vec();
    let shown: Rc<Shown> = ui.remember(|| Shown {
        url: RefCell::new(String::new()),
        asked_at: Cell::new(0),
        alpha: Rc::new(Anim::new(0.0)),
        job: RefCell::new(None),
        slot: (!ahead.is_empty()).then(|| (images.new_slot(), Rc::downgrade(images))),
    });
    let url = url.map(str::to_string);
    let images = images.clone();
    // Never on the first pass's guess (the window's size): that would load the cover
    // at the wrong size and fade in one already in memory.
    ui.box_with_known_constraints(modifier, Align::TOP_START, move |ui, c| {
        let (Some(url), Some(c)) = (url, c) else {
            return;
        };
        let (w, h) = (c.max_w, c.max_h);
        if w <= 0 || h <= 0 || w == zui::geom::INF || h == zui::geom::INF {
            return;
        }
        if let Some((slot, _)) = &shown.slot {
            let keys = std::iter::once(&url).chain(&ahead).map(|u| (u.clone(), w as u32, h as u32)).collect();
            images.hold(*slot, keys);
        }
        let image = images.cached(&url, w as u32, h as u32);
        let new_url = *shown.url.borrow() != url;
        match &image {
            Some(_) if new_url => {
                // Already in memory: shown at once (Coil skips the crossfade for memory hits).
                *shown.url.borrow_mut() = url.clone();
                if let Some(job) = shown.job.borrow_mut().take() {
                    job.cancel();
                }
                shown.alpha.snap_to(1.0);
            }
            None => {
                if new_url {
                    *shown.url.borrow_mut() = url.clone();
                    shown.asked_at.set(rt::elapsed_ms());
                    shown.alpha.snap_to(0.0);
                }
                images.load(&url, w as u32, h as u32, !zui::building_offscreen());
            }
            Some(_) => {}
        }
        if image.is_some() {
            for next in &ahead {
                images.load(next, w as u32, h as u32, false);
            }
        }
        let Some(image) = image else { return };
        // Arrived almost at once: just show it.
        if shown.alpha.value() < 1.0 && !shown.alpha.is_running() && rt::elapsed_ms() - shown.asked_at.get() <= INSTANT_MS {
            shown.alpha.snap_to(1.0);
        }
        // Arrived after a moment: fade in.
        if shown.alpha.value() < 1.0 && !shown.alpha.is_running() && shown.job.borrow().is_none() {
            let alpha = shown.alpha.clone();
            let s = Rc::downgrade(&shown);
            let job = rt::spawn(async move {
                alpha.animate_to(1.0, Spec::tween(CROSSFADE_MS, 0, Easing::Linear)).await;
                if let Some(s) = s.upgrade() {
                    s.job.borrow_mut().take();
                }
            });
            *shown.job.borrow_mut() = Some(job);
        }
        let alpha = shown.alpha.clone();
        ui.image(&image, ContentScale::Crop, 1.0, Modifier::new().fill_max_size().graphics_layer(move |l, _| l.alpha = alpha.value()));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(size: u32) -> Rc<Image> {
        Image::new(Pixmap::new(size, size).unwrap())
    }

    /// The Now playing cover keeps the covers it shows and may show next; those of songs before
    /// go when the window is quiet, unless on screen; other covers stay.
    #[test]
    fn trim_lets_go_of_covers_a_changing_picture_no_longer_holds() {
        let images = Images::new(api::http_agent(), || None);
        let key = |name: &str| (name.to_string(), 40, 40);
        let slot = images.new_slot();
        images.hold(slot, vec![key("song 1"), key("song 2")]);
        images.insert(key("song 1"), picture(40));
        images.insert(key("song 2"), picture(40));
        images.insert(key("album tile"), picture(40));
        // Next song: song 1 was the previous and is now two back; song 3 is next.
        images.hold(slot, vec![key("song 2"), key("song 3"), key("song 1")]);
        images.insert(key("song 3"), picture(40));
        images.hold(slot, vec![key("song 3"), key("song 4"), key("song 2")]);
        images.insert(key("song 4"), picture(40));
        let on_screen = images.cached("song 2", 40, 40);
        images.hold(slot, vec![key("song 4"), key("song 5"), key("song 3")]);
        images.trim();
        let kept = |name: &str| images.memory.borrow().contains_key(&key(name));
        assert!(!kept("song 1"), "two songs back, not on screen: gone");
        assert!(kept("song 2"), "still drawn somewhere: kept");
        assert!(kept("song 3") && kept("song 4"), "the previous and the current");
        assert!(kept("album tile"), "not the changing picture's: kept");
        assert_eq!(images.memory_bytes(), 4 * 40 * 40 * 4);
        drop(on_screen);
        images.trim();
        assert!(!images.memory.borrow().contains_key(&key("song 2")));
        assert_eq!(images.memory_bytes(), 3 * 40 * 40 * 4);
        // The picture went (the panel closed): what it held goes at the next trim.
        images.let_go(slot);
        images.trim();
        assert_eq!(images.memory_bytes(), 40 * 40 * 4);
        assert!(kept("album tile"));
    }

    /// Settled: covers the page shown uses stay (and those decoded since it was built, those a
    /// picture holds, and those a changing picture may show next); a page left behind's go.
    #[test]
    fn settle_keeps_the_covers_of_the_page_shown() {
        let images = Images::new(api::http_agent(), || None);
        let key = |name: &str| (name.to_string(), 40, 40);
        for name in ["playlist row", "home tile", "home row", "next song"] {
            images.insert(key(name), picture(40));
        }
        let slot = images.new_slot();
        images.hold(slot, vec![key("now playing"), key("next song")]);
        images.insert(key("now playing"), picture(40));
        // Home is built: it asks for its covers; one is drawn (held by the display list).
        images.begin_build();
        let drawn = images.cached("home tile", 40, 40);
        images.cached("home row", 40, 40);
        drop(images.cached("home row", 40, 40));
        // A cover decoded after the build (read-ahead, or one arriving).
        images.insert(key("arrived"), picture(40));
        let held = images.cached("playlist row", 40, 40);
        images.begin_build();
        images.cached("home tile", 40, 40);
        images.cached("home row", 40, 40);
        images.settle();
        let kept = |name: &str| images.memory.borrow().contains_key(&key(name));
        assert!(kept("home tile") && kept("home row"), "the page shown");
        assert!(kept("now playing") && kept("next song"), "a changing picture's");
        assert!(kept("playlist row"), "still held by a picture");
        drop(held);
        images.settle();
        assert!(!kept("playlist row"), "a page left behind's");
        assert!(!kept("arrived"), "not on the page shown since it was built");
        assert_eq!(images.memory_bytes(), 4 * 40 * 40 * 4);
        drop(drawn);
    }
}
