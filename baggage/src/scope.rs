// Copyright 2026 tison <wander4096@gmail.com>
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use std::cell::RefCell;
use std::marker::PhantomData;
use std::pin::Pin;
use std::rc::Rc;
use std::task::Context;
use std::task::Poll;

use crate::Baggage;

thread_local! {
    static CURRENT: RefCell<Vec<(u64, Baggage)>> = const { RefCell::new(Vec::new()) };
}

/// Keeps a snapshot active on the current thread until this guard is dropped.
#[must_use = "Keep the guard alive for synchronous work and drop it before awaiting."]
pub struct BaggageGuard {
    id: Option<u64>,
    thread: PhantomData<Rc<()>>,
}

impl Drop for BaggageGuard {
    fn drop(&mut self) {
        let Some(id) = self.id else {
            return;
        };
        let _ = CURRENT.try_with(|slot| {
            let mut stack = slot.borrow_mut();
            let index = stack.iter().rposition(|(active, _)| *active == id)?;
            Some(stack.remove(index))
        });
    }
}

impl Baggage {
    /// Captures the innermost active snapshot, or an empty one outside a scope.
    ///
    /// New threads and tasks spawned onto another executor do not inherit the caller's baggage.
    /// Tasks polled inline on this thread can still see its active snapshot.
    /// During thread teardown an unavailable context reads as empty.
    pub fn current() -> Self {
        CURRENT
            .try_with(|slot| match slot.borrow().last() {
                Some((_, baggage)) => baggage.clone(),
                None => Self::new(),
            })
            .unwrap_or_default()
    }

    /// Makes this complete snapshot current until the returned guard is dropped.
    ///
    /// Drop the guard before any `.await`. Use [`InBaggage`] to bind a future instead.
    pub fn enter(&self) -> BaggageGuard {
        let id = CURRENT.try_with(|slot| {
            let mut stack = slot.borrow_mut();
            let id = stack.last().map_or(0, |(id, _)| id + 1);
            stack.push((id, self.clone()));
            id
        });
        BaggageGuard {
            id: id.ok(),
            thread: PhantomData,
        }
    }
}

/// Binds a snapshot to a future during each poll and while dropping the future.
///
/// ```
/// use baggage::Baggage;
/// use baggage::InBaggage;
///
/// # async fn example() {
/// let job = {
///     let _guard = Baggage::current().with("queue", "imports").enter();
///     async { Baggage::current() }.in_baggage()
/// };
/// assert_eq!(job.await.get("queue"), Some("imports"));
/// # }
/// ```
pub trait InBaggage: Future + Sized {
    /// Captures the current snapshot immediately, before the first poll.
    fn in_baggage(self) -> BaggageFuture<Self> {
        self.with_baggage(Baggage::current())
    }

    /// Uses the supplied snapshot, restoring the caller's baggage between polls.
    fn with_baggage(self, baggage: Baggage) -> BaggageFuture<Self> {
        BaggageFuture {
            baggage,
            future: Some(self),
        }
    }
}

impl<F: Future> InBaggage for F {}

// Pinning is structural for future and non-structural for baggage: never move F out of future
// once pinned (including in Drop), and rely on auto Unpin (F: Unpin).
/// A future that makes its bound snapshot current while polling and dropping the inner future.
#[must_use = "futures do nothing unless you `.await` or poll them"]
pub struct BaggageFuture<F> {
    baggage: Baggage,
    future: Option<F>,
}

impl<F> Drop for BaggageFuture<F> {
    fn drop(&mut self) {
        // Match the discriminant directly. is_some() would create an &Option<F> and retag
        // a suspended coroutine as shared, invalidating its internal &mut self-borrows.
        let Some(_) = self.future else {
            return;
        };
        let _guard = self.baggage.enter();
        self.future = None;
    }
}

impl<F: Future> Future for BaggageFuture<F> {
    type Output = F::Output;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut guard = None;
        // SAFETY: BaggageFuture is not #[repr(packed)] and auto Unpin requires F: Unpin.
        // Drop assigns self.future = None in place without moving the pinned F.
        #[expect(
            unsafe_code,
            reason = "structural pin projection of BaggageFuture::future"
        )]
        let mut future = unsafe {
            self.map_unchecked_mut(|this| {
                guard = Some(this.baggage.enter());
                &mut this.future
            })
        };
        let poll = future
            .as_mut()
            .as_pin_mut()
            .expect("BaggageFuture polled after completion")
            .poll(cx);
        if poll.is_ready() {
            future.set(None);
        }
        poll
    }
}
