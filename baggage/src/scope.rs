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
use std::future::poll_fn;
use std::marker::PhantomData;
use std::pin::Pin;
use std::rc::Rc;

use crate::Baggage;

thread_local! {
    static CURRENT: RefCell<Vec<Option<Baggage>>> = const { RefCell::new(Vec::new()) };
}

/// Keeps a snapshot active on the current thread until this guard is dropped.
#[must_use = "Keep the guard alive for synchronous work and drop it before awaiting."]
pub struct BaggageGuard {
    index: Option<usize>,
    thread: PhantomData<Rc<()>>,
}

impl Drop for BaggageGuard {
    fn drop(&mut self) {
        let Some(index) = self.index else {
            return;
        };
        let _ = CURRENT.try_with(|slot| {
            let mut stack = slot.borrow_mut();
            stack[index] = None;
            while matches!(stack.last(), Some(None)) {
                stack.pop();
            }
        });
    }
}

impl Baggage {
    /// Captures the innermost active snapshot, or an empty one outside a scope.
    ///
    /// New threads and independently spawned tasks start without the caller's baggage.
    /// During thread teardown an unavailable context reads as empty.
    pub fn current() -> Self {
        CURRENT
            .try_with(|slot| match slot.borrow().last() {
                Some(Some(baggage)) => baggage.clone(),
                _ => Self::new(),
            })
            .unwrap_or_default()
    }

    /// Makes this complete snapshot current until the returned guard is dropped.
    ///
    /// Drop the guard before any `.await`. Use [`InBaggage`] to bind a future instead.
    pub fn enter(&self) -> BaggageGuard {
        let index = CURRENT.try_with(|slot| {
            let mut stack = slot.borrow_mut();
            let index = stack.len();
            stack.push(Some(self.clone()));
            index
        });
        BaggageGuard {
            index: index.ok(),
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
    fn in_baggage(self) -> impl Future<Output = Self::Output> {
        self.with_baggage(Baggage::current())
    }

    /// Uses the supplied snapshot, restoring the caller's baggage between polls.
    fn with_baggage(self, baggage: Baggage) -> impl Future<Output = Self::Output> {
        let mut task = Bound {
            baggage,
            future: Some(Box::pin(self)),
        };
        poll_fn(move |cx| {
            let _guard = task.baggage.enter();
            task.future.as_mut().unwrap().as_mut().poll(cx)
        })
    }
}

impl<F: Future> InBaggage for F {}

struct Bound<F> {
    baggage: Baggage,
    future: Option<Pin<Box<F>>>,
}

impl<F> Drop for Bound<F> {
    fn drop(&mut self) {
        let _guard = self.baggage.enter();
        drop(self.future.take());
    }
}
