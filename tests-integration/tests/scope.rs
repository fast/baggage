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

use std::future::poll_fn;
use std::panic::catch_unwind;
use std::pin::Pin;
use std::task::Context;
use std::task::Poll;
use std::task::Waker;

use baggage::Baggage;

#[test]
fn nested_scopes_restore_the_outer_snapshot_on_unwind() {
    let outer = Baggage::from([("user", "alice"), ("job", "import")]);
    outer.scope(|| {
        let mut inner = Baggage::current();
        inner.insert("user", "bob");
        let captured = inner.scope(Baggage::current);
        assert_eq!(captured.get("job"), Some("import"));
        assert_eq!(captured.get("user"), Some("bob"));
        assert_eq!(Baggage::current().get("user"), Some("alice"));
        let result = catch_unwind(|| inner.scope(|| panic!("abort job")));
        assert!(result.is_err());
        assert_eq!(Baggage::current().get("user"), Some("alice"));
        Baggage::new().scope(|| assert!(Baggage::current().is_empty()));
        assert_eq!(Baggage::current().get("job"), Some("import"));
    });
    assert!(Baggage::current().is_empty());
}

fn poll_once<F: Future>(future: Pin<&mut F>) -> Poll<F::Output> {
    future.poll(&mut Context::from_waker(Waker::noop()))
}

fn job(id: &'static str) -> impl Future<Output = ()> {
    let mut first = true;
    Baggage::from([("job", id)]).scope_async(poll_fn(move |cx| {
        assert_eq!(Baggage::current().get("job"), Some(id));
        if first {
            first = false;
            cx.waker().wake_by_ref();
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    }))
}

#[test]
fn interleaving_and_cancelling_tasks_restores_the_polling_context() {
    let mut a = Box::pin(job("a"));
    let mut b = Box::pin(job("b"));
    Baggage::from([("job", "outer")]).scope(|| {
        assert!(poll_once(a.as_mut()).is_pending());
        assert_eq!(Baggage::current().get("job"), Some("outer"));
        assert!(poll_once(b.as_mut()).is_pending());
        drop(a);
        assert_eq!(Baggage::current().get("job"), Some("outer"));
        assert!(poll_once(b.as_mut()).is_ready());
        assert_eq!(Baggage::current().get("job"), Some("outer"));
    });
}

#[test]
fn a_pending_task_carries_its_snapshot_to_another_thread() {
    let mut task = Box::pin(job("migrating"));
    assert!(poll_once(task.as_mut()).is_pending());
    Baggage::from([("job", "parent")]).scope(|| {
        std::thread::spawn(move || {
            assert!(Baggage::current().is_empty());
            assert!(poll_once(task.as_mut()).is_ready());
            assert!(Baggage::current().is_empty());
        })
        .join()
        .unwrap();
        assert_eq!(Baggage::current().get("job"), Some("parent"));
    });
}
