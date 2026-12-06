//! A future completed from another thread.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Waker};

struct Slot<T> {
    value: Option<T>,
    waker: Option<Waker>,
}

/// The waiting side.
pub struct Completion<T>(Arc<Mutex<Slot<T>>>);

/// The completing side.
pub struct Completer<T>(Arc<Mutex<Slot<T>>>);

/// A pair: give the [`Completer`] to the worker, await the [`Completion`].
pub fn completion<T>() -> (Completion<T>, Completer<T>) {
    let slot = Arc::new(Mutex::new(Slot {
        value: None,
        waker: None,
    }));
    (Completion(Arc::clone(&slot)), Completer(slot))
}

impl<T> Completer<T> {
    pub fn complete(self, value: T) {
        let waker = {
            let mut s = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            s.value = Some(value);
            s.waker.take()
        };
        if let Some(w) = waker {
            w.wake();
        }
    }
}

impl<T> Future for Completion<T> {
    type Output = T;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<T> {
        let mut s = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(v) = s.value.take() {
            return Poll::Ready(v);
        }
        s.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}
