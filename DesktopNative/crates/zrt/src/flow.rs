//! Kotlin's StateFlow and SharedFlow, for the main thread.
//!
//! - [`StateFlow`] holds a value; setting a different value tells listeners and the UI.
//! - [`Events`] (a SharedFlow) delivers each emitted value to every listener, on the next turn
//!   of the loop (so a listener never runs inside the code that emitted).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::task::{Poll, Waker};

use crate::rt;

pub struct StateFlow<T> {
    inner: Rc<StateInner<T>>,
}

/// Another handle to the same flow (as sharing a StateFlow object in Kotlin).
impl<T> Clone for StateFlow<T> {
    fn clone(&self) -> Self {
        StateFlow { inner: self.inner.clone() }
    }
}

struct StateInner<T> {
    value: RefCell<T>,
    version: Cell<u64>,
    listeners: RefCell<Vec<Rc<dyn Fn(&T)>>>,
    waiters: RefCell<Vec<Waker>>,
    /// Listeners are due to hear the newest value (on the next turn; several sets conflate).
    pending: Cell<bool>,
}

impl<T: Clone + PartialEq + 'static> StateFlow<T> {
    pub fn new(value: T) -> Self {
        StateFlow {
            inner: Rc::new(StateInner {
                value: RefCell::new(value),
                version: Cell::new(0),
                listeners: RefCell::new(Vec::new()),
                waiters: RefCell::new(Vec::new()),
                pending: Cell::new(false),
            }),
        }
    }

    pub fn get(&self) -> T {
        self.inner.value.borrow().clone()
    }

    /// Reads the value without cloning it.
    pub fn with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        f(&self.inner.value.borrow())
    }

    /// How many times the value changed (screens use it to tell what's new).
    pub fn version(&self) -> u64 {
        self.inner.version.get()
    }

    /// Sets the value. Nothing happens if it's equal to the current one (StateFlow semantics).
    /// Listeners hear the newest value on the next turn of the loop (a burst of changes
    /// conflates, as a StateFlow collector would see it).
    pub fn set(&self, value: T) {
        if *self.inner.value.borrow() == value {
            return;
        }
        *self.inner.value.borrow_mut() = value;
        self.inner.version.set(self.inner.version.get() + 1);
        for waker in self.inner.waiters.borrow_mut().drain(..) {
            waker.wake();
        }
        if !self.inner.listeners.borrow().is_empty() && !self.inner.pending.replace(true) {
            let inner = self.inner.clone();
            rt::defer(move || {
                inner.pending.set(false);
                let listeners: Vec<Rc<dyn Fn(&T)>> = inner.listeners.borrow().clone();
                let value = inner.value.borrow().clone();
                for listener in listeners {
                    listener(&value);
                }
            });
        }
        rt::request_redraw();
    }

    pub fn update(&self, f: impl FnOnce(&T) -> T) {
        let next = f(&self.inner.value.borrow());
        self.set(next);
    }

    /// Calls [listener] with every new value (conflated, on the next turn).
    pub fn subscribe(&self, listener: impl Fn(&T) + 'static) {
        self.inner.listeners.borrow_mut().push(Rc::new(listener));
    }

    /// Waits until the value changes from what it is now.
    pub async fn changed(&self) {
        let start = self.inner.version.get();
        std::future::poll_fn(|cx| {
            if self.inner.version.get() != start {
                Poll::Ready(())
            } else {
                self.inner.waiters.borrow_mut().push(cx.waker().clone());
                Poll::Pending
            }
        })
        .await
    }

    /// Waits until [predicate] holds for the value (checks it at once first).
    pub async fn first(&self, predicate: impl Fn(&T) -> bool) -> T {
        loop {
            {
                let value = self.inner.value.borrow();
                if predicate(&value) {
                    return value.clone();
                }
            }
            self.changed().await;
        }
    }
}

/// A SharedFlow of events. Each listener gets each value once, on the next turn of the loop.
pub struct Events<T> {
    listeners: RefCell<Vec<(u64, Rc<dyn Fn(&T)>)>>,
    next_id: Cell<u64>,
}

impl<T> Default for Events<T> {
    fn default() -> Self {
        Events { listeners: RefCell::new(Vec::new()), next_id: Cell::new(0) }
    }
}

/// Lets a listener stop listening (a screen that goes away).
pub struct Subscription {
    remove: Option<Box<dyn FnOnce()>>,
}

impl Subscription {
    pub fn none() -> Self {
        Subscription { remove: None }
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(remove) = self.remove.take() {
            remove();
        }
    }
}

impl<T: Clone + 'static> Events<T> {
    pub fn new() -> Rc<Self> {
        Rc::new(Self::default())
    }

    /// `emit` / `tryEmit`: every listener gets [value] on the next turn.
    pub fn emit(&self, value: T) {
        let listeners: Vec<Rc<dyn Fn(&T)>> = self.listeners.borrow().iter().map(|(_, l)| l.clone()).collect();
        if listeners.is_empty() {
            return;
        }
        rt::defer(move || {
            for listener in listeners {
                listener(&value);
            }
        });
    }

    /// Listens for as long as the app runs.
    pub fn subscribe(&self, listener: impl Fn(&T) + 'static) {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        self.listeners.borrow_mut().push((id, Rc::new(listener)));
    }

    /// Listens until the returned [Subscription] is dropped.
    pub fn subscribe_scoped(self: &Rc<Self>, listener: impl Fn(&T) + 'static) -> Subscription {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        self.listeners.borrow_mut().push((id, Rc::new(listener)));
        let me = Rc::downgrade(self);
        Subscription {
            remove: Some(Box::new(move || {
                if let Some(events) = me.upgrade() {
                    events.listeners.borrow_mut().retain(|(i, _)| *i != id);
                }
            })),
        }
    }
}
