//! Home's state (HomeViewModel.kt): rows of albums (recently played, most played, recently
//! added, random), then every song, page by page (never the whole library at once), with
//! search and shuffle-everything.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use zotify_core::data::error::AppError;
use zotify_core::data::models::{Album, Song};
use zotify_core::data::repository::{MusicRepository, join_limited};
use zotify_core::playback::queue::PlaybackQueue;
use zotify_core::playback::source::QueueSource;
use zrt::flow::StateFlow;
use zrt::rt::{self, Job};
use zui::textfield::TextFieldState;

#[derive(Clone, Debug, PartialEq)]
pub struct HomeUiState {
    /// What's being searched for (as typed).
    pub query: String,
    pub songs: Rc<Vec<Song>>,
    /// The query [songs] belong to. Lags [query] while a new search is on its way.
    pub songs_query: String,
    /// First page is loading (shows skeletons).
    pub loading: bool,
    pub refreshing: bool,
    pub loading_more: bool,
    pub end_reached: bool,
    /// The list couldn't load.
    pub error: Option<AppError>,
    /// Loading the next page failed; stop auto-loading until a refresh.
    pub page_failed: bool,
    /// How many songs the whole library has, once the server has said.
    pub library_size: Option<i32>,
}

impl Default for HomeUiState {
    fn default() -> Self {
        HomeUiState {
            query: String::new(),
            songs: Rc::new(Vec::new()),
            songs_query: String::new(),
            loading: true,
            refreshing: false,
            loading_more: false,
            end_reached: false,
            error: None,
            page_failed: false,
            library_size: None,
        }
    }
}

/// A row of albums on Home, like "Recently played". [kind] is Navidrome's name for the list.
#[derive(Clone, Debug, PartialEq)]
pub struct AlbumShelf {
    pub kind: &'static str,
    pub title: &'static str,
    pub albums: Rc<Vec<Album>>,
}

const PAGE_SIZE: i32 = 100;
const SHELF_SIZE: i32 = 15;
const RECENT: &str = "recent";
const FREQUENT: &str = "frequent";

fn shelves() -> Vec<AlbumShelf> {
    [(RECENT, "Recently played"), (FREQUENT, "Most played"), ("newest", "Recently added"), ("random", "Random albums")]
        .into_iter()
        .map(|(kind, title)| AlbumShelf { kind, title, albums: Rc::new(Vec::new()) })
        .collect()
}

pub struct HomeViewModel {
    repository: Rc<MusicRepository>,
    queue: Rc<PlaybackQueue>,
    show_error: Rc<dyn Fn(AppError)>,
    pub state: StateFlow<HomeUiState>,
    /// What's typed in the search field.
    pub search_text: Rc<TextFieldState>,
    /// The album rows, in the order they show. Empty rows are hidden.
    pub shelves: StateFlow<Rc<Vec<AlbumShelf>>>,
    load_job: RefCell<Option<Job>>,
    shelves_job: RefCell<Option<Job>>,
    shelves_loaded_at: Cell<i64>,
}

impl HomeViewModel {
    pub fn new(repository: Rc<MusicRepository>, queue: Rc<PlaybackQueue>, show_error: Rc<dyn Fn(AppError)>) -> Rc<HomeViewModel> {
        let vm = Rc::new(HomeViewModel {
            repository,
            queue,
            show_error,
            state: StateFlow::new(HomeUiState::default()),
            search_text: TextFieldState::new(""),
            shelves: StateFlow::new(Rc::new(shelves())),
            load_job: RefCell::new(None),
            shelves_job: RefCell::new(None),
            shelves_loaded_at: Cell::new(0),
        });
        vm.load(true, 0);
        vm.load_shelves(shelves().iter().map(|s| s.kind).collect());
        vm.load_library_size();
        vm
    }

    fn update(&self, f: impl FnOnce(&mut HomeUiState)) {
        let mut s = self.state.get();
        f(&mut s);
        self.state.set(s);
    }

    /// The search field's text changed (checked as the page is built: snapshotFlow).
    pub fn on_query_change(self: &Rc<Self>, query: String) {
        if query == self.state.with(|s| s.query.clone()) {
            return;
        }
        self.update(|s| s.query = query);
        // Wait for a pause in typing before searching.
        self.load(true, 300);
    }

    pub fn refresh(self: &Rc<Self>) {
        self.update(|s| s.refreshing = true);
        self.load(true, 0);
        self.load_shelves(shelves().iter().map(|s| s.kind).collect());
        self.load_library_size();
    }

    /// The library's size for Home's subtitle. An extra: if it fails, the subtitle counts
    /// what's loaded.
    fn load_library_size(self: &Rc<Self>) {
        let this = self.clone();
        rt::spawn(async move {
            if let Ok(size) = this.repository.library_size().await
                && size > 0
            {
                this.update(|s| s.library_size = Some(size));
            }
        });
    }

    /// Coming back to Home: what you've played lately may have changed, so those rows are
    /// fetched again (at most every 30 s). The random row stays put until a refresh.
    pub fn refresh_played_shelves(self: &Rc<Self>) {
        if rt::elapsed_ms() - self.shelves_loaded_at.get() < 30_000 {
            return;
        }
        self.load_shelves(vec![RECENT, FREQUENT]);
    }

    /// Fetches the rows of [kinds]; a row that fails keeps what it had (they're extras).
    fn load_shelves(self: &Rc<Self>, kinds: Vec<&'static str>) {
        if let Some(job) = self.shelves_job.borrow_mut().take() {
            job.cancel();
        }
        self.shelves_loaded_at.set(rt::elapsed_ms());
        let this = self.clone();
        let job = rt::spawn(async move {
            let repository = this.repository.clone();
            let futures: Vec<Pin<Box<dyn Future<Output = (&'static str, Option<Vec<Album>>)>>>> = kinds
                .iter()
                .map(|&kind| {
                    let r = repository.clone();
                    Box::pin(async move { (kind, r.album_list(kind, SHELF_SIZE).await.ok()) }) as Pin<Box<dyn Future<Output = _>>>
                })
                .collect();
            let count = futures.len().max(1);
            let fetched = join_limited(futures, count).await;
            let updated: Vec<AlbumShelf> = this
                .shelves
                .get()
                .iter()
                .map(|shelf| match fetched.iter().find(|(k, _)| *k == shelf.kind) {
                    Some((_, Some(albums))) => AlbumShelf { albums: Rc::new(albums.clone()), ..shelf.clone() },
                    _ => shelf.clone(),
                })
                .collect();
            this.shelves.set(Rc::new(updated));
        });
        *self.shelves_job.borrow_mut() = Some(job);
    }

    pub fn retry(self: &Rc<Self>) {
        self.update(|s| {
            s.error = None;
            s.loading = true;
        });
        self.load(true, 0);
    }

    /// Called as the list nears its end.
    pub fn load_more(self: &Rc<Self>) {
        let s = self.state.get();
        if s.loading || s.loading_more || s.end_reached || s.page_failed || s.error.is_some() {
            return;
        }
        self.load(false, 0);
    }

    /// A song was clicked. In the library it plays from there through everything (shuffled
    /// across the whole library if shuffle is on); in search results, through the results.
    pub fn play(&self, index: usize) {
        let s = self.state.get();
        if s.songs_query.trim().is_empty() {
            self.queue.play_library(None, &s.songs, index as i32, None);
        } else {
            self.queue.play_list(&s.songs, index as i32, None, None);
        }
    }

    /// The shuffle button, which is about the whole library. Off: shuffle everything (keeping
    /// the current song if the library is already playing). On: back to the library in
    /// order, carrying on after the current song.
    pub fn toggle_shuffle(&self, is_on: bool, source: &QueueSource, now_playing_id: Option<&str>) {
        let playing_library = matches!(source, QueueSource::Library { genre: None, .. }) && now_playing_id.is_some();
        if is_on {
            let s = self.state.get();
            let index = if s.songs_query.trim().is_empty() { s.songs.iter().position(|song| Some(song.id.as_str()) == now_playing_id) } else { None };
            self.queue.set_shuffle(false, index.map(|i| i as i32 + 1).unwrap_or(0));
        } else if playing_library {
            self.queue.set_shuffle(true, 0);
        } else {
            self.queue.shuffle_library(None);
        }
    }

    fn load(self: &Rc<Self>, reset: bool, debounce_ms: i64) {
        if reset {
            if let Some(job) = self.load_job.borrow_mut().take() {
                job.cancel();
            }
        } else if self.load_job.borrow().as_ref().is_some_and(|j| j.is_active()) {
            return;
        }
        let s = self.state.get();
        let query = s.query.clone();
        let offset = if reset { 0 } else { s.songs.len() as i32 };
        if reset && !s.refreshing && s.songs.is_empty() {
            // Nothing on screen yet: show placeholders. Otherwise keep the current list until
            // the new one arrives, so typing in search doesn't make the list flicker.
            self.update(|s| {
                s.loading = true;
                s.error = None;
            });
        } else if !reset {
            self.update(|s| s.loading_more = true);
        }
        let this = self.clone();
        let job = rt::spawn(async move {
            if debounce_ms > 0 {
                rt::sleep_ms(debounce_ms).await;
            }
            match this.repository.songs(&query, offset, PAGE_SIZE).await {
                Ok(page) => {
                    let end = (page.len() as i32) < PAGE_SIZE;
                    this.update(|s| {
                        // Navidrome can repeat a song across page edges; keep each song once.
                        let merged = if reset {
                            page
                        } else {
                            let mut seen = HashSet::new();
                            s.songs.iter().chain(page.iter()).filter(|song| seen.insert(song.id.clone())).cloned().collect()
                        };
                        s.songs = Rc::new(merged);
                        s.songs_query = query;
                        s.loading = false;
                        s.refreshing = false;
                        s.loading_more = false;
                        s.end_reached = end;
                        s.page_failed = false;
                        s.error = None;
                    });
                }
                Err(e) => {
                    let s = this.state.get();
                    if reset && (s.songs.is_empty() || !s.refreshing) {
                        this.update(|s| {
                            s.songs = Rc::new(Vec::new());
                            s.songs_query = query;
                            s.loading = false;
                            s.refreshing = false;
                            s.loading_more = false;
                            s.error = Some(e);
                        });
                    } else {
                        // Keep what's on screen; just say what went wrong.
                        (this.show_error)(e);
                        this.update(|s| {
                            s.loading = false;
                            s.refreshing = false;
                            s.loading_more = false;
                            s.page_failed = !reset;
                        });
                    }
                }
            }
        });
        *self.load_job.borrow_mut() = Some(job);
    }
}

/// Home's subtitle: the library's size, or how many results.
pub fn subtitle_for(state: &HomeUiState) -> Option<String> {
    if state.loading || state.error.is_some() {
        return None;
    }
    let count = state.songs.len();
    if count == 0 {
        return None; // The empty / no-results message says it already.
    }
    let plus = if state.end_reached { "" } else { "+" };
    Some(if !state.songs_query.trim().is_empty() {
        if count == 1 { "1 result".to_string() } else { format!("{count}{plus} results") }
    } else if let Some(total) = state.library_size {
        // The whole library, once the server has said how big it is ("4,126 songs").
        if total == 1 { "1 song".to_string() } else { format!("{} songs", group_thousands(total)) }
    } else if count == 1 {
        "1 song".to_string()
    } else {
        format!("{count}{plus} songs")
    })
}

/// NumberFormat.getIntegerInstance() in an English locale: 4126 → "4,126".
pub fn group_thousands(n: i32) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thousands() {
        assert_eq!(group_thousands(4126), "4,126");
        assert_eq!(group_thousands(999), "999");
        assert_eq!(group_thousands(1_234_567), "1,234,567");
    }
}
