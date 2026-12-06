//! Cooperative cancellation (Constitution law 7: strict resource cleanup).
//!
//! A std-only equivalent of `tokio_util::sync::CancellationToken`, so the
//! application layer stays runtime-agnostic and works on WebAssembly.
//! Tokens form a tree: cancelling a parent cancels every descendant.

use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::task::{Context, Poll, Waker};

/// Shared cancellation signal. Cloning shares the same signal.
#[derive(Clone)]
pub struct CancellationToken {
    inner: Arc<Inner>,
}

struct Inner {
    cancelled: AtomicBool,
    next_waiter: AtomicU64,
    waiters: Mutex<HashMap<u64, Waker>>,
    children: Mutex<Vec<Weak<Inner>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panic while holding these locks cannot leave the data inconsistent
    // (plain inserts and removes), so a poisoned lock is safe to reuse.
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Inner {
    fn new(cancelled: bool) -> Arc<Self> {
        Arc::new(Self {
            cancelled: AtomicBool::new(cancelled),
            next_waiter: AtomicU64::new(0),
            waiters: Mutex::new(HashMap::new()),
            children: Mutex::new(Vec::new()),
        })
    }

    fn cancel(&self) {
        if self.cancelled.swap(true, Ordering::AcqRel) {
            return; // already cancelled
        }
        let wakers: Vec<Waker> = lock(&self.waiters).drain().map(|(_, w)| w).collect();
        for w in wakers {
            w.wake();
        }
        let children: Vec<Arc<Inner>> = lock(&self.children)
            .drain(..)
            .filter_map(|c| c.upgrade())
            .collect();
        for child in children {
            child.cancel();
        }
    }
}

impl CancellationToken {
    /// A new, independent, not-yet-cancelled token.
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Inner::new(false),
        }
    }

    /// A token cancelled together with `self`, which can also be cancelled
    /// on its own without affecting `self`.
    #[must_use]
    pub fn child_token(&self) -> Self {
        let child = Inner::new(false);
        {
            let mut children = lock(&self.inner.children);
            children.retain(|c| c.strong_count() > 0);
            children.push(Arc::downgrade(&child));
        }
        // Close the race with a concurrent `cancel()` on the parent.
        if self.is_cancelled() {
            child.cancel();
        }
        Self { inner: child }
    }

    /// Signals cancellation to this token, all clones and all descendants.
    pub fn cancel(&self) {
        self.inner.cancel();
    }

    /// Whether cancellation has been signalled.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.inner.cancelled.load(Ordering::Acquire)
    }

    /// A future that completes once the token is cancelled.
    pub fn cancelled(&self) -> Cancelled {
        Cancelled {
            token: self.clone(),
            waiter: None,
        }
    }
}

impl Default for CancellationToken {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for CancellationToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CancellationToken")
            .field("cancelled", &self.is_cancelled())
            .finish()
    }
}

/// Future returned by [`CancellationToken::cancelled`]. Dropping it
/// unregisters its waker, so waiting never leaks memory.
#[derive(Debug)]
#[must_use = "futures do nothing unless awaited"]
pub struct Cancelled {
    token: CancellationToken,
    waiter: Option<u64>,
}

impl Future for Cancelled {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if self.token.is_cancelled() {
            return Poll::Ready(());
        }
        let inner = Arc::clone(&self.token.inner);
        let id = *self
            .waiter
            .get_or_insert_with(|| inner.next_waiter.fetch_add(1, Ordering::Relaxed));
        lock(&inner.waiters).insert(id, cx.waker().clone());
        // Re-check: cancel() may have drained the waiters before our insert.
        if self.token.is_cancelled() {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }
}

impl Drop for Cancelled {
    fn drop(&mut self) {
        if let Some(id) = self.waiter {
            lock(&self.token.inner.waiters).remove(&id);
        }
    }
}

/// Outcome of [`with_cancellation`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome<T> {
    Completed(T),
    Cancelled,
}

/// Runs `fut` until it completes or `token` is cancelled, whichever comes
/// first. On cancellation the inner future is dropped, which releases every
/// resource it owns.
pub async fn with_cancellation<F: Future>(fut: F, token: &CancellationToken) -> Outcome<F::Output> {
    let mut fut = std::pin::pin!(fut);
    let mut cancelled = std::pin::pin!(token.cancelled());
    std::future::poll_fn(move |cx| {
        if cancelled.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Outcome::Cancelled);
        }
        fut.as_mut().poll(cx).map(Outcome::Completed)
    })
    .await
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::atomic::AtomicUsize;
    use std::task::Wake;
    use std::thread;
    use std::time::Duration;

    use super::*;

    /// Minimal single-future executor for tests (no runtime dependency).
    pub(crate) fn block_on<F: Future>(fut: F) -> F::Output {
        struct ThreadWaker(thread::Thread);
        impl Wake for ThreadWaker {
            fn wake(self: Arc<Self>) {
                self.0.unpark();
            }
        }
        let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
        let mut cx = Context::from_waker(&waker);
        let mut fut = std::pin::pin!(fut);
        loop {
            if let Poll::Ready(v) = fut.as_mut().poll(&mut cx) {
                return v;
            }
            thread::park();
        }
    }

    #[test]
    fn cancel_wakes_a_waiting_task_on_another_thread() {
        let token = CancellationToken::new();
        let remote = token.clone();
        let handle = thread::spawn(move || {
            thread::sleep(Duration::from_millis(20));
            remote.cancel();
        });
        block_on(token.cancelled());
        assert!(token.is_cancelled());
        assert!(handle.join().is_ok());
    }

    #[test]
    fn parent_cancels_children_but_not_vice_versa() {
        let parent = CancellationToken::new();
        let a = parent.child_token();
        let b = parent.child_token();
        let grandchild = a.child_token();
        b.cancel();
        assert!(b.is_cancelled() && !parent.is_cancelled() && !a.is_cancelled());
        parent.cancel();
        assert!(a.is_cancelled() && grandchild.is_cancelled());
        // Children created after cancellation start cancelled.
        assert!(parent.child_token().is_cancelled());
    }

    #[test]
    fn dropped_waiters_are_unregistered() {
        let token = CancellationToken::new();
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        for _ in 0..100 {
            let mut fut = Box::pin(token.cancelled());
            assert!(fut.as_mut().poll(&mut cx).is_pending());
        }
        assert_eq!(lock(&token.inner.waiters).len(), 0, "waker map leaked");
    }

    #[test]
    fn with_cancellation_drops_the_inner_future() {
        struct DropCounter(Arc<AtomicUsize>);
        impl Drop for DropCounter {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }
        let drops = Arc::new(AtomicUsize::new(0));
        let guard = DropCounter(Arc::clone(&drops));
        let token = CancellationToken::new();
        token.cancel();
        let never = async move {
            let _g = guard;
            std::future::pending::<()>().await;
        };
        assert_eq!(
            block_on(with_cancellation(never, &token)),
            Outcome::Cancelled
        );
        assert_eq!(drops.load(Ordering::SeqCst), 1);
        let live = CancellationToken::new();
        assert_eq!(
            block_on(with_cancellation(async { 7 }, &live)),
            Outcome::Completed(7)
        );
    }
}
