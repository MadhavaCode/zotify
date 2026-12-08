//! The Library tab's state (LibraryViewModel.kt): playlists, albums, artists and genres from
//! the server.

use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use zotify_core::data::error::AppError;
use zotify_core::data::models::{Album, Artist, Genre, Playlist};
use zotify_core::data::playlist_editor::PlaylistEditor;
use zotify_core::data::repository::MusicRepository;
use zrt::flow::{StateFlow, Subscription};
use zrt::rt::{self, Job};
use zui::textfield::TextFieldState;

/// The Library's lists. [shown] false keeps one out of the pills (on the phone, Albums and
/// Genres are hidden for now; the desktop shows all four).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LibrarySection {
    Playlists,
    Albums,
    Artists,
    Genres,
}

impl LibrarySection {
    pub const ALL: [LibrarySection; 4] = [LibrarySection::Playlists, LibrarySection::Albums, LibrarySection::Artists, LibrarySection::Genres];

    pub fn label(self) -> &'static str {
        match self {
            LibrarySection::Playlists => "Playlists",
            LibrarySection::Albums => "Albums",
            LibrarySection::Artists => "Artists",
            LibrarySection::Genres => "Genres",
        }
    }

    pub fn shown(self) -> bool {
        true
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SectionState<T> {
    pub items: Rc<Vec<T>>,
    /// Loaded at least once (so an empty list really means "none").
    pub loaded: bool,
    /// First load in progress.
    pub loading: bool,
    pub refreshing: bool,
    pub loading_more: bool,
    pub end_reached: bool,
    pub error: Option<AppError>,
    /// Loading the next page failed; stop auto-loading until a refresh.
    pub page_failed: bool,
}

impl<T> Default for SectionState<T> {
    fn default() -> Self {
        SectionState {
            items: Rc::new(Vec::new()),
            loaded: false,
            loading: false,
            refreshing: false,
            loading_more: false,
            end_reached: false,
            error: None,
            page_failed: false,
        }
    }
}

type Fetch<T> = Rc<dyn Fn(i32) -> Pin<Box<dyn Future<Output = Result<Vec<T>, AppError>>>>>;
type Check<T> = Rc<dyn Fn(Vec<T>) -> Pin<Box<dyn Future<Output = Option<Vec<T>>>>>>;

/// One list in the library. Loads the first time it's shown. With a [page_size] it loads page
/// by page as you scroll; otherwise all at once.
pub struct SectionLoader<T: Clone + PartialEq + 'static> {
    page_size: Option<i32>,
    show_error: Rc<dyn Fn(AppError)>,
    /// After a load: the items put right (e.g. playlist counts), or None if they're right.
    check: Option<Check<T>>,
    fetch: Fetch<T>,
    pub state: StateFlow<SectionState<T>>,
    job: RefCell<Option<Job>>,
}

impl<T: Clone + PartialEq + 'static> SectionLoader<T> {
    fn new(page_size: Option<i32>, show_error: Rc<dyn Fn(AppError)>, check: Option<Check<T>>, fetch: Fetch<T>) -> Rc<Self> {
        Rc::new(SectionLoader { page_size, show_error, check, fetch, state: StateFlow::new(SectionState::default()), job: RefCell::new(None) })
    }

    fn update(&self, f: impl FnOnce(&mut SectionState<T>)) {
        let mut s = self.state.get();
        f(&mut s);
        self.state.set(s);
    }

    pub fn ensure_loaded(self: &Rc<Self>) {
        let s = self.state.get();
        if !s.loaded && !s.loading && s.error.is_none() {
            self.load(true);
        }
    }

    pub fn refresh(self: &Rc<Self>) {
        self.update(|s| s.refreshing = true);
        self.load(true);
    }

    pub fn retry(self: &Rc<Self>) {
        self.update(|s| s.error = None);
        self.load(true);
    }

    /// Fetches it again in the background, keeping what's on screen meanwhile.
    pub fn reload(self: &Rc<Self>) {
        if self.state.with(|s| s.loaded) {
            self.load(true);
        }
    }

    pub fn load_more(self: &Rc<Self>) {
        let s = self.state.get();
        if self.page_size.is_none()
            || !s.loaded
            || s.loading_more
            || s.end_reached
            || s.page_failed
            || self.job.borrow().as_ref().is_some_and(|j| j.is_active())
        {
            return;
        }
        self.load(false);
    }

    fn load(self: &Rc<Self>, reset: bool) {
        if let Some(job) = self.job.borrow_mut().take() {
            job.cancel();
        }
        let s = self.state.get();
        let offset = if reset { 0 } else { s.items.len() as i32 };
        if !reset {
            self.update(|s| s.loading_more = true);
        } else if !s.refreshing {
            self.update(|s| {
                s.loading = true;
                s.error = None;
            });
        }
        let this = self.clone();
        let job = rt::spawn(async move {
            match (this.fetch)(offset).await {
                Ok(page) => {
                    let end = this.page_size.is_none_or(|size| (page.len() as i32) < size);
                    let checked = page.clone();
                    this.update(|s| {
                        s.items = if reset {
                            Rc::new(page)
                        } else {
                            let mut all = (*s.items).clone();
                            all.extend(page);
                            Rc::new(all)
                        };
                        s.loaded = true;
                        s.loading = false;
                        s.refreshing = false;
                        s.loading_more = false;
                        s.end_reached = end;
                        s.error = None;
                        s.page_failed = false;
                    });
                    if reset
                        && let Some(check) = this.check.clone()
                        && let Some(fixed) = check(checked).await
                    {
                        this.update(|s| s.items = Rc::new(fixed));
                    }
                }
                Err(e) => {
                    if this.state.with(|s| s.items.is_empty()) {
                        this.update(|s| {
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
        *self.job.borrow_mut() = Some(job);
    }
}

const ALBUM_PAGE: i32 = 60;

pub struct LibraryViewModel {
    pub section: StateFlow<LibrarySection>,
    pub playlists: Rc<SectionLoader<Playlist>>,
    pub albums: Rc<SectionLoader<Album>>,
    pub artists: Rc<SectionLoader<Artist>>,
    pub genres: Rc<SectionLoader<Genre>>,
    /// What's typed in the Artists search: narrows the list of artists (all already loaded).
    pub artist_search: Rc<TextFieldState>,
    _changes: Subscription,
}

impl LibraryViewModel {
    pub fn new(repository: Rc<MusicRepository>, editor: &Rc<PlaylistEditor>, show_error: Rc<dyn Fn(AppError)>) -> Rc<LibraryViewModel> {
        let r = repository.clone();
        let check_repo = repository.clone();
        let playlists = SectionLoader::<Playlist>::new(
            None,
            show_error.clone(),
            Some(Rc::new(move |list: Vec<Playlist>| {
                let r = check_repo.clone();
                Box::pin(async move { r.check_playlist_counts(&list).await })
            })),
            Rc::new(move |_| {
                let r = r.clone();
                Box::pin(async move { r.playlists().await })
            }),
        );
        let r = repository.clone();
        let albums = SectionLoader::<Album>::new(
            Some(ALBUM_PAGE),
            show_error.clone(),
            None,
            Rc::new(move |offset| {
                let r = r.clone();
                Box::pin(async move { r.albums(offset, ALBUM_PAGE).await })
            }),
        );
        let r = repository.clone();
        let artists = SectionLoader::<Artist>::new(
            None,
            show_error.clone(),
            None,
            Rc::new(move |_| {
                let r = r.clone();
                Box::pin(async move { r.artists().await })
            }),
        );
        let r = repository.clone();
        let genres = SectionLoader::<Genre>::new(
            None,
            show_error,
            None,
            Rc::new(move |_| {
                let r = r.clone();
                Box::pin(async move { r.genres().await })
            }),
        );
        playlists.ensure_loaded();
        // A playlist was made or changed (here or from a song's menu): show it as it is now.
        let p = playlists.clone();
        let changes = editor.changes.subscribe_scoped(move |_| p.reload());
        Rc::new(LibraryViewModel {
            section: StateFlow::new(LibrarySection::Playlists),
            playlists,
            albums,
            artists,
            genres,
            artist_search: TextFieldState::new(""),
            _changes: changes,
        })
    }

    pub fn select(&self, section: LibrarySection) {
        self.section.set(section);
        self.ensure_loaded(section);
    }

    pub fn ensure_loaded(&self, section: LibrarySection) {
        match section {
            LibrarySection::Playlists => self.playlists.ensure_loaded(),
            LibrarySection::Albums => self.albums.ensure_loaded(),
            LibrarySection::Artists => self.artists.ensure_loaded(),
            LibrarySection::Genres => self.genres.ensure_loaded(),
        }
    }

    pub fn refresh(&self, section: LibrarySection) {
        match section {
            LibrarySection::Playlists => self.playlists.refresh(),
            LibrarySection::Albums => self.albums.refresh(),
            LibrarySection::Artists => self.artists.refresh(),
            LibrarySection::Genres => self.genres.refresh(),
        }
    }

    /// The loader's common state (items count, flags) for [section].
    pub fn summary(&self, section: LibrarySection) -> SectionState<()> {
        fn strip<T: Clone + PartialEq>(s: SectionState<T>) -> SectionState<()> {
            SectionState {
                items: Rc::new(vec![(); s.items.len()]),
                loaded: s.loaded,
                loading: s.loading,
                refreshing: s.refreshing,
                loading_more: s.loading_more,
                end_reached: s.end_reached,
                error: s.error,
                page_failed: s.page_failed,
            }
        }
        match section {
            LibrarySection::Playlists => strip(self.playlists.state.get()),
            LibrarySection::Albums => strip(self.albums.state.get()),
            LibrarySection::Artists => strip(self.artists.state.get()),
            LibrarySection::Genres => strip(self.genres.state.get()),
        }
    }
}
