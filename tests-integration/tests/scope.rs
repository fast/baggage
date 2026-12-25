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

use std::cell::Cell;
use std::future::pending;
use std::future::poll_fn;
use std::marker::PhantomPinned;
use std::panic::AssertUnwindSafe;
use std::panic::catch_unwind;
use std::pin::Pin;
use std::pin::pin;
use std::task::Context;
use std::task::Poll;
use std::task::Waker;

use baggage::Baggage;
use baggage::BaggageFuture;
use baggage::InBaggage;

#[test]
fn nested_scopes_restore_the_outer_snapshot_on_unwind() {
    let outer = Baggage::from([("user", "alice"), ("job", "import")]).enter();
    let inner = Baggage::current().with("user", "bob");
    let captured = {
        let _guard = inner.enter();
        Baggage::current()
    };
    assert_eq!(captured.get("job"), Some("import"));
    assert_eq!(captured.get("user"), Some("bob"));
    assert_eq!(Baggage::current().get("user"), Some("alice"));
    let result = catch_unwind(|| {
        let _guard = inner.enter();
        panic!("abort job");
    });
    assert!(result.is_err());
    assert_eq!(Baggage::current().get("user"), Some("alice"));
    {
        let _guard = Baggage::new().enter();
        assert!(Baggage::current().is_empty());
    }
    assert_eq!(Baggage::current().get("job"), Some("import"));
    drop(outer);
    assert!(Baggage::current().is_empty());
}

#[test]
fn dropping_guards_out_of_order_skips_expired_snapshots() {
    let base = Baggage::new().with("id", "base").enter();
    let middle = Baggage::new().with("id", "middle").enter();
    let inner = Baggage::new().with("id", "inner").enter();
    drop(middle);
    assert_eq!(Baggage::current().get("id"), Some("inner"));
    let next = Baggage::new().with("id", "next").enter();
    drop(inner);
    assert_eq!(Baggage::current().get("id"), Some("next"));
    drop(next);
    assert_eq!(Baggage::current().get("id"), Some("base"));
    drop(base);
    assert!(Baggage::current().is_empty());
}

fn poll_once<F: Future>(future: Pin<&mut F>) -> Poll<F::Output> {
    future.poll(&mut Context::from_waker(Waker::noop()))
}

fn job(id: &'static str) -> impl Future<Output = ()> {
    let mut first = true;
    poll_fn(move |cx| {
        assert_eq!(Baggage::current().get("job"), Some(id));
        if first {
            first = false;
            cx.waker().wake_by_ref();
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    })
    .with_baggage(Baggage::from([("job", id)]))
}

#[test]
fn interleaving_and_cancelling_tasks_restores_the_polling_context() {
    let mut a = Box::pin(job("a"));
    let mut b = pin!(job("b"));
    let _guard = Baggage::from([("job", "outer")]).enter();
    assert!(poll_once(a.as_mut()).is_pending());
    assert_eq!(Baggage::current().get("job"), Some("outer"));
    assert!(poll_once(b.as_mut()).is_pending());
    drop(a);
    assert_eq!(Baggage::current().get("job"), Some("outer"));
    assert!(poll_once(b.as_mut()).is_ready());
    assert_eq!(Baggage::current().get("job"), Some("outer"));
}

#[test]
fn a_pending_task_carries_its_snapshot_to_another_thread() {
    let mut task = Box::pin(job("migrating"));
    assert!(poll_once(task.as_mut()).is_pending());
    let _guard = Baggage::from([("job", "parent")]).enter();
    std::thread::spawn(move || {
        assert!(Baggage::current().is_empty());
        assert!(poll_once(task.as_mut()).is_ready());
        assert!(Baggage::current().is_empty());
    })
    .join()
    .unwrap();
    assert_eq!(Baggage::current().get("job"), Some("parent"));
}

#[test]
fn capture_precedes_poll_and_preserves_wire_properties() {
    let request = Baggage::from_header("user=alice;origin=edge");
    let task = {
        let _guard = request.enter();
        async { Baggage::current() }.in_baggage()
    };
    std::thread::spawn(move || {
        let _guard = Baggage::new().with("user", "bob").enter();
        assert_eq!(poll_once(pin!(task)), Poll::Ready(request));
        assert_eq!(Baggage::current().get("user"), Some("bob"));
    })
    .join()
    .unwrap();
}

#[test]
fn bound_future_is_polled_inline() {
    let marker = 0u8;
    let probe = poll_fn(move |_| Poll::Ready(std::ptr::from_ref(&marker).addr()));
    let mut task = pin!(probe.in_baggage());
    let bound = task.as_ref().get_ref();
    let start = std::ptr::from_ref(bound).addr();
    let range = start..start + size_of_val(bound);
    assert!(matches!(poll_once(task.as_mut()), Poll::Ready(addr) if range.contains(&addr)));
}

struct Record<'a>(&'a mut Option<Baggage>);

impl Drop for Record<'_> {
    fn drop(&mut self) {
        *self.0 = Some(Baggage::current());
    }
}

#[test]
fn named_future_exposes_its_snapshot_and_drops_locals_in_it_on_completion() {
    let caller = Baggage::from([("id", "caller")]);
    let _guard = caller.enter();
    let bound = Baggage::from([("id", "task")]);
    let mut seen = None;
    let task: BaggageFuture<_> = async {
        let _record = Record(&mut seen);
    }
    .with_baggage(bound.clone());
    assert_eq!(task.baggage(), &bound);
    assert_eq!(poll_once(pin!(task)), Poll::Ready(()));
    assert_eq!(seen, Some(bound));
    assert_eq!(Baggage::current(), caller);
}

#[test]
fn cancellation_drops_the_future_in_its_snapshot_even_before_polling() {
    let _guard = Baggage::new().with("id", "caller").enter();
    for started in [false, true] {
        let mut seen = None;
        let record = Record(&mut seen);
        {
            let task = async move {
                pending::<()>().await;
                drop(record);
            }
            .with_baggage(Baggage::new().with("id", "task"));
            if started {
                assert!(poll_once(pin!(task)).is_pending());
            }
        }
        assert_eq!(seen.unwrap().get("id"), Some("task"));
        assert_eq!(Baggage::current().get("id"), Some("caller"));
    }
}

#[test]
fn a_mutable_borrow_into_the_future_survives_repolling_and_cancellation() {
    let task = async {
        let mut seen = None;
        let _record = Record(&mut seen);
        pending::<()>().await;
    };
    let mut task = pin!(task.in_baggage());
    assert!(poll_once(task.as_mut()).is_pending());
    assert!(poll_once(task.as_mut()).is_pending());
}

fn pinned_probe(seen: &Cell<Option<Baggage>>) -> impl Future<Output = ()> {
    struct Probe<'a> {
        address: Cell<Option<usize>>,
        seen: &'a Cell<Option<Baggage>>,
        _pin: PhantomPinned,
    }

    impl Future for Probe<'_> {
        type Output = ();

        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
            let address = std::ptr::from_ref(&*self).addr();
            if let Some(first) = self.address.get() {
                assert_eq!(first, address);
                return Poll::Ready(());
            }
            self.address.set(Some(address));
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    }

    impl Drop for Probe<'_> {
        fn drop(&mut self) {
            assert_eq!(self.address.get(), Some(std::ptr::from_ref(self).addr()));
            self.seen.set(Some(Baggage::current()));
        }
    }

    Probe {
        address: Cell::new(None),
        seen,
        _pin: PhantomPinned,
    }
}

#[test]
fn cancellation_drops_a_pinned_future_in_place_with_its_snapshot() {
    let bound = Baggage::from([("id", "task")]);
    let seen = Cell::new(None);
    let mut task = Box::pin(pinned_probe(&seen).with_baggage(bound.clone()));
    assert!(poll_once(task.as_mut()).is_pending());
    drop(task);
    assert_eq!(seen.take(), Some(bound));
}

#[test]
fn ready_drops_the_pinned_future_before_the_wrapper() {
    let caller = Baggage::from([("id", "caller")]);
    let _guard = caller.enter();
    let bound = Baggage::from([("id", "task")]);
    let seen = Cell::new(None);
    let mut task = Box::pin(pinned_probe(&seen).with_baggage(bound.clone()));
    assert!(poll_once(task.as_mut()).is_pending());
    assert_eq!(seen.take(), None);
    assert!(poll_once(task.as_mut()).is_ready());
    assert_eq!(seen.take(), Some(bound));
    assert_eq!(Baggage::current(), caller);
    drop(task);
    assert_eq!(seen.take(), None);
}

#[test]
fn a_panicking_poll_restores_the_caller() {
    let _guard = Baggage::new().with("id", "caller").enter();
    let mut task = Box::pin(
        async {
            assert_eq!(Baggage::current().get("id"), Some("task"));
            panic!("abort job");
        }
        .with_baggage(Baggage::new().with("id", "task")),
    );
    assert!(catch_unwind(AssertUnwindSafe(|| poll_once(task.as_mut()))).is_err());
    assert_eq!(Baggage::current().get("id"), Some("caller"));
}
