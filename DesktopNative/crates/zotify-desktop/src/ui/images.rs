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
}

pub struct Images {
    agent: ureq::Agent,
    credentials: Rc<dyn Fn() -> Option<Credentials>>,
    memory: RefCell<HashMap<Key, Entry>>,
    memory_bytes: Cell<usize>,
    clock: Cell<u64>,
    /// Covers on their way; a newly opened window waits for those on screen before it shows.
    loading: RefCell<HashMap<Key, Option<Hold>>>,
    failed: RefCell<HashMap<Key, i64>>,
    /// Bumped when the memory is let go (window closed): loads started before are dropped.
    generation: Cell<u64>,
}

impl Images {
    pub fn new(agent: ureq::Agent, credentials: impl Fn() -> Option<Credentials> + 'static) -> Rc<Images> {
        Rc::new(Images {
            agent,
            credentials: Rc::new(credentials),
            memory: RefCell::new(HashMap::new()),
            memory_bytes: Cell::new(0),
            clock: Cell::new(0),
            loading: RefCell::new(HashMap::new()),
            failed: RefCell::new(HashMap::new()),
            generation: Cell::new(0),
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
        let mut memory = self.memory.borrow_mut();
        if let Some(old) = memory.insert(key, Entry { image, bytes, used: t }) {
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
}

/// AsyncImage(model = url, contentScale = Crop) filling [modifier]'s size; nothing is drawn
/// until the picture is ready.
/// [ahead]: pictures that may replace it, decoded at the same size after it, quietly, so they
/// show at once when they do.
#[track_caller]
pub fn async_image(ui: &mut Ui, images: &Rc<Images>, url: Option<&str>, ahead: &[String], modifier: Modifier) {
    let ahead = ahead.to_vec();
    let shown: Rc<Shown> =
        ui.remember(|| Shown { url: RefCell::new(String::new()), asked_at: Cell::new(0), alpha: Rc::new(Anim::new(0.0)), job: RefCell::new(None) });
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
