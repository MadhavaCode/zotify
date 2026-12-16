//! Tabs, routes and back stacks (Navigator.kt). Each tab has its own back stack: opening an
//! album from Library and switching to Home and back leaves you on that album.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use zui::ui::Ui;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tab {
    Home,
    Library,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Route {
    Home,
    Library,
    Album(String),
    Artist(String),
    Playlist(String),
    Genre {
        name: String,
        song_count: i32,
    },
    /// Your liked songs.
    Liked,
}

/// One screen on a back stack. It keeps its view models and scroll positions while you visit a
/// deeper one, and lets them go when you leave it for good.
pub struct Entry {
    pub id: u64,
    pub route: Route,
    store: RefCell<HashMap<String, Rc<dyn Any>>>,
}

impl Entry {
    fn new(route: Route) -> Rc<Entry> {
        thread_local!(static NEXT: Cell<u64> = const { Cell::new(1) });
        let id = NEXT.with(|n| {
            let v = n.get();
            n.set(v + 1);
            v
        });
        Rc::new(Entry { id, route, store: RefCell::new(HashMap::new()) })
    }

    /// The value kept under [name] for this screen (made by [init] the first time).
    pub fn keep<T: 'static>(&self, name: &str, init: impl FnOnce() -> T) -> Rc<T> {
        if let Some(v) = self.store.borrow().get(name).cloned()
            && let Ok(v) = v.downcast::<T>()
        {
            return v;
        }
        let v = Rc::new(init());
        self.store.borrow_mut().insert(name.to_string(), v.clone());
        v
    }

    /// Scroll positions go (lists start at the top again); everything else stays.
    fn forget_scroll(&self) {
        self.store.borrow_mut().retain(|_, v| !v.is::<Rc<zui::lazy::LazyState>>());
    }

    /// The screen left for good: its state goes.
    pub fn clear(&self) {
        self.store.borrow_mut().clear();
    }
}

/// The value kept for the screen being built (viewModel { } / rememberSaveable).
pub fn kept<T: 'static>(ui: &Ui, name: &str, init: impl FnOnce() -> T) -> Rc<T> {
    match ui.local::<Entry>() {
        Some(entry) => entry.keep(name, init),
        None => Rc::new(init()),
    }
}

/// How the last change happened, so the page change can animate to match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Forward,
    Back,
    Tab,
}

/// The most pages a tab keeps (its root included). Going deeper lets the oldest go, so
/// wandering for days never grows the stacks.
const MAX_DEPTH: usize = 12;

pub struct Navigator {
    home: RefCell<Vec<Rc<Entry>>>,
    library: RefCell<Vec<Rc<Entry>>>,
    tab: Cell<Tab>,
    last_move: Cell<Move>,
    /// Goes up each time a tab's root page should scroll back to the top.
    scroll_to_top: Cell<u32>,
}

impl Navigator {
    pub fn new() -> Navigator {
        Navigator {
            home: RefCell::new(vec![Entry::new(Route::Home)]),
            library: RefCell::new(vec![Entry::new(Route::Library)]),
            tab: Cell::new(Tab::Home),
            last_move: Cell::new(Move::Tab),
            scroll_to_top: Cell::new(0),
        }
    }

    fn stack(&self) -> &RefCell<Vec<Rc<Entry>>> {
        match self.tab.get() {
            Tab::Home => &self.home,
            Tab::Library => &self.library,
        }
    }

    pub fn tab(&self) -> Tab {
        self.tab.get()
    }
    pub fn last_move(&self) -> Move {
        self.last_move.get()
    }
    pub fn scroll_to_top(&self) -> u32 {
        self.scroll_to_top.get()
    }
    pub fn current(&self) -> Rc<Entry> {
        self.stack().borrow().last().cloned().unwrap_or_else(|| Entry::new(Route::Home))
    }
    /// How deep the current tab is (1 = its root page).
    #[cfg(test)]
    pub fn depth(&self) -> usize {
        self.stack().borrow().len()
    }

    /// Opens [route] from a page. A page already on the stack moves to the top (keeping its
    /// state) instead of being opened twice; past [MAX_DEPTH] the oldest pages go.
    pub fn open(&self, route: Route) {
        let mut stack = self.stack().borrow_mut();
        if stack.last().is_some_and(|e| e.route == route) {
            return;
        }
        self.last_move.set(Move::Forward);
        let entry = match stack.iter().skip(1).position(|e| e.route == route) {
            Some(i) => stack.remove(i + 1),
            None => Entry::new(route),
        };
        stack.push(entry);
        while stack.len() > MAX_DEPTH {
            // Never the one showing (the top) or the one leaving (just under it).
            stack.remove(1).clear();
        }
        zui::request_frame();
    }

    /// Opens [route] as the tab's only page over its root (the sidebar's Liked Songs and
    /// playlists): whatever was between goes, so clicking between them never piles pages up.
    pub fn open_top(&self, route: Route) {
        let mut stack = self.stack().borrow_mut();
        if stack.last().is_some_and(|e| e.route == route) {
            return;
        }
        self.last_move.set(Move::Forward);
        let entry = match stack.iter().skip(1).position(|e| e.route == route) {
            Some(i) => stack.remove(i + 1),
            None => Entry::new(route),
        };
        // The page showing now lets go of its state once it has slid away (pages()); any
        // under it aren't showing, so they let go here.
        let last = stack.len() - 1;
        for e in stack.iter().take(last).skip(1) {
            e.clear();
        }
        stack.truncate(1);
        stack.push(entry);
        zui::request_frame();
    }

    /// Back: up one page, or from Library's root to Home. False if there's nowhere to go.
    pub fn back(&self) -> bool {
        let popped = {
            let mut stack = self.stack().borrow_mut();
            if stack.len() > 1 { stack.pop() } else { None }
        };
        if popped.is_some() {
            self.last_move.set(Move::Back);
            zui::request_frame();
            return true;
        }
        if self.tab.get() != Tab::Home {
            self.leave_tab();
            self.last_move.set(Move::Tab);
            self.tab.set(Tab::Home);
            self.enter_tab();
            zui::request_frame();
            return true;
        }
        false
    }

    /// Clicking the tab you're on goes back to its root, then to the top of it. A tab always
    /// opens on its own page: leaving one lets its pages go, so Home shows Home and Library
    /// shows Library, whatever was open there before.
    pub fn select(&self, tab: Tab) {
        if tab != self.tab.get() {
            self.leave_tab();
            self.last_move.set(Move::Tab);
            self.tab.set(tab);
            self.enter_tab();
            zui::request_frame();
            return;
        }
        let mut stack = self.stack().borrow_mut();
        if stack.len() > 1 {
            self.last_move.set(Move::Back);
            // Pages under the top one aren't showing, so nothing else will let them go.
            let last = stack.len() - 1;
            for entry in &stack[1..last] {
                entry.clear();
            }
            stack.truncate(1);
        } else {
            self.scroll_to_top.set(self.scroll_to_top.get() + 1);
        }
        zui::request_frame();
    }

    /// The tab you're on is being left: back to its root page.
    fn leave_tab(&self) {
        let mut stack = self.stack().borrow_mut();
        // The page showing lets go of its state once it has faded away (pages()); the ones
        // under it aren't showing, so they let go here.
        let last = stack.len() - 1;
        for entry in stack.iter().take(last).skip(1) {
            entry.clear();
        }
        stack.truncate(1);
    }

    /// A tab comes up fresh, at the top of its page (it wasn't showing, so nothing jumps).
    fn enter_tab(&self) {
        if let Some(root) = self.stack().borrow().first() {
            root.forget_scroll();
        }
    }

    /// Closes every page showing [route] (a playlist just deleted): the one you're looking at
    /// goes back, any others are dropped quietly.
    pub fn close(&self, route: &Route) {
        let current = self.current();
        for stack in [&self.home, &self.library] {
            let mut s = stack.borrow_mut();
            let mut i = 1;
            while i < s.len() {
                if s[i].route == *route && !Rc::ptr_eq(&s[i], &current) {
                    s[i].clear();
                    s.remove(i);
                } else {
                    i += 1;
                }
            }
        }
        if current.route == *route {
            self.back();
        }
        zui::request_frame();
    }

    /// The pages on the current tab's back stack (the ones you can go back to).
    pub fn page_ids(&self) -> Vec<u64> {
        self.stack().borrow().iter().map(|e| e.id).collect()
    }

    /// Whether [entry] is still on any back stack (if not, its state can go).
    pub fn contains(&self, entry: &Rc<Entry>) -> bool {
        [&self.home, &self.library].iter().any(|s| s.borrow().iter().any(|e| Rc::ptr_eq(e, entry)))
    }

    /// Lets go of every page's state (signing out).
    pub fn clear(&self) {
        for stack in [&self.home, &self.library] {
            for entry in stack.borrow().iter() {
                entry.clear();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stacks_per_tab() {
        let n = Navigator::new();
        n.open(Route::Album("a".into()));
        assert_eq!(n.depth(), 2);
        n.select(Tab::Library);
        assert_eq!(n.depth(), 1);
        assert_eq!(n.last_move(), Move::Tab);
        n.open(Route::Artist("x".into()));
        n.select(Tab::Home);
        assert_eq!(n.depth(), 1, "Home is always Home");
        assert_eq!(n.current().route, Route::Home);
        n.select(Tab::Library);
        assert_eq!(n.depth(), 1, "Library is always Library");
        assert_eq!(n.current().route, Route::Library);
        n.open(Route::Artist("x".into()));
        assert!(n.back());
        assert_eq!(n.last_move(), Move::Back);
        assert!(n.back());
        assert_eq!(n.tab(), Tab::Home);
        assert!(!n.back());
    }

    #[test]
    fn close_drops_hidden_pages() {
        let n = Navigator::new();
        n.open(Route::Playlist("p".into()));
        n.open(Route::Album("a".into()));
        n.close(&Route::Playlist("p".into()));
        assert_eq!(n.depth(), 2);
        assert_eq!(n.current().route, Route::Album("a".into()));
        n.close(&Route::Album("a".into()));
        assert_eq!(n.depth(), 1);
    }

    #[test]
    fn sidebar_pages_never_pile_up() {
        let n = Navigator::new();
        for _ in 0..500 {
            n.open_top(Route::Liked);
            n.open_top(Route::Playlist("p".into()));
        }
        assert_eq!(n.depth(), 2);
        assert_eq!(n.current().route, Route::Playlist("p".into()));
        n.open(Route::Album("a".into()));
        n.open_top(Route::Liked);
        assert_eq!(n.depth(), 2);
        assert!(n.back());
        assert_eq!(n.depth(), 1);
    }

    #[test]
    fn open_moves_a_page_up_and_stays_bounded() {
        let n = Navigator::new();
        n.open(Route::Album("a".into()));
        n.open(Route::Artist("x".into()));
        let album = n.stack().borrow()[1].clone();
        n.open(Route::Album("a".into()));
        assert_eq!(n.depth(), 3);
        assert!(Rc::ptr_eq(&n.current(), &album));
        for i in 0..100 {
            n.open(Route::Album(i.to_string()));
        }
        assert_eq!(n.depth(), MAX_DEPTH);
        assert_eq!(n.stack().borrow()[0].route, Route::Home);
    }

    #[test]
    fn a_tab_opens_at_the_top() {
        let n = Navigator::new();
        let list = n.current().keep("home.list", || Rc::new(zui::lazy::LazyState::new(7, 0)));
        let other = n.current().keep("home.other", || 5);
        n.select(Tab::Library);
        n.select(Tab::Home);
        assert!(!Rc::ptr_eq(&list, &n.current().keep("home.list", || Rc::new(zui::lazy::LazyState::new(0, 0)))));
        assert!(Rc::ptr_eq(&other, &n.current().keep("home.other", || 6)));
    }

    #[test]
    fn select_same_tab_scrolls_to_top() {
        let n = Navigator::new();
        n.select(Tab::Home);
        assert_eq!(n.scroll_to_top(), 1);
    }
}
