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
use std::pin::pin;

use crate::Baggage;

thread_local! {
    static CURRENT: RefCell<Baggage> = RefCell::default();
}

struct Restore(Baggage);

impl Drop for Restore {
    fn drop(&mut self) {
        let _ = CURRENT.try_with(|slot| std::mem::swap(&mut *slot.borrow_mut(), &mut self.0));
    }
}

impl Baggage {
    /// Captures the innermost active snapshot, or an empty one outside a scope.
    ///
    /// A new thread or independently spawned task does not inherit the caller's baggage.
    /// Capture it before spawning and use [`Self::scope`] or [`Self::scope_async`] in the child.
    /// During thread teardown an unavailable context reads as empty.
    pub fn current() -> Self {
        CURRENT
            .try_with(|slot| slot.borrow().clone())
            .unwrap_or_default()
    }

    /// Runs `f` with this snapshot as the complete current baggage on this thread.
    ///
    /// The previous snapshot is restored on return or unwinding. To inherit outer fields,
    /// start with [`Self::current`] and edit that snapshot before entering the nested scope.
    /// Use [`Self::scope_async`] for a future returned by `f`.
    pub fn scope<R>(&self, f: impl FnOnce() -> R) -> R {
        let _restore = CURRENT
            .try_with(|slot| Restore(slot.replace(self.clone())))
            .ok();
        f()
    }

    /// Makes this snapshot current while polling `future`, even if it moves between threads.
    ///
    /// The previous context is restored after each poll, including when the future yields or
    /// unwinds. Other tasks on the same thread can run between polls without inheriting it.
    ///
    /// # Cancellation
    ///
    /// Dropping the wrapper drops the inner future outside this scope. Work already performed
    /// by the inner future is not rolled back.
    ///
    /// # Examples
    ///
    /// ```
    /// use baggage::Baggage;
    ///
    /// # async fn example() {
    /// let job = Baggage::from([("queue", "imports")]);
    /// job.scope_async(async {
    ///     assert_eq!(Baggage::current().get("queue"), Some("imports"));
    /// })
    /// .await;
    /// # }
    /// ```
    pub async fn scope_async<F: Future>(self, future: F) -> F::Output {
        let mut future = pin!(future);
        poll_fn(|cx| self.scope(|| future.as_mut().poll(cx))).await
    }
}
