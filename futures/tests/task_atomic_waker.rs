use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    ptr,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    task::{RawWaker, RawWakerVTable, Waker},
    thread,
};

use futures::{
    executor::block_on,
    future::poll_fn,
    task::{AtomicWaker, Poll},
};

#[test]
fn basic() {
    let atomic_waker = Arc::new(AtomicWaker::new());
    let atomic_waker_copy = atomic_waker.clone();

    let returned_pending = Arc::new(AtomicUsize::new(0));
    let returned_pending_copy = returned_pending.clone();

    let woken = Arc::new(AtomicUsize::new(0));
    let woken_copy = woken.clone();

    let t = thread::spawn(move || {
        let mut pending_count = 0;

        block_on(poll_fn(move |cx| {
            if woken_copy.load(Ordering::Relaxed) == 1 {
                Poll::Ready(())
            } else {
                // Assert we return pending exactly once
                assert_eq!(0, pending_count);
                pending_count += 1;
                atomic_waker_copy.register(cx.waker());

                returned_pending_copy.store(1, Ordering::Relaxed);

                Poll::Pending
            }
        }))
    });

    while returned_pending.load(Ordering::Relaxed) == 0 {}

    // give spawned thread some time to sleep in `block_on`
    thread::yield_now();

    woken.store(1, Ordering::Relaxed);
    atomic_waker.wake();

    t.join().unwrap();
}

unsafe fn panic_clone(_: *const ()) -> RawWaker {
    panic!("clone panics");
}

unsafe fn noop(_: *const ()) {}

static PANIC_CLONE_VTABLE: RawWakerVTable = RawWakerVTable::new(panic_clone, noop, noop, noop);

unsafe fn panic_drop_clone(data: *const ()) -> RawWaker {
    RawWaker::new(data, &PANIC_DROP_VTABLE)
}

unsafe fn panic_drop(_: *const ()) {
    panic!("drop panics");
}

static PANIC_DROP_VTABLE: RawWakerVTable =
    RawWakerVTable::new(panic_drop_clone, noop, noop, panic_drop);

unsafe fn count_clone(data: *const ()) -> RawWaker {
    RawWaker::new(data, &COUNT_VTABLE)
}

unsafe fn count_wake(data: *const ()) {
    (*(data as *const AtomicUsize)).fetch_add(1, Ordering::SeqCst);
}

static COUNT_VTABLE: RawWakerVTable =
    RawWakerVTable::new(count_clone, count_wake, count_wake, noop);

#[test]
fn register_panic_does_not_lose_later_wakes() {
    let atomic_waker = AtomicWaker::new();
    let bad = unsafe { Waker::from_raw(RawWaker::new(ptr::null(), &PANIC_CLONE_VTABLE)) };
    let wakes = AtomicUsize::new(0);
    let good = unsafe {
        Waker::from_raw(RawWaker::new(&wakes as *const AtomicUsize as *const (), &COUNT_VTABLE))
    };

    // Cloning the waker panics while the registering lock is held.
    assert!(catch_unwind(AssertUnwindSafe(|| atomic_waker.register(&bad))).is_err());

    atomic_waker.register(&good);
    atomic_waker.wake();
    assert_eq!(wakes.load(Ordering::SeqCst), 1);
}

#[test]
fn register_panic_dropping_old_waker_does_not_lose_later_wakes() {
    let atomic_waker = AtomicWaker::new();
    let bad = unsafe { Waker::from_raw(RawWaker::new(ptr::null(), &PANIC_DROP_VTABLE)) };
    let wakes = AtomicUsize::new(0);
    let good = unsafe {
        Waker::from_raw(RawWaker::new(&wakes as *const AtomicUsize as *const (), &COUNT_VTABLE))
    };

    atomic_waker.register(&bad);

    // Dropping the old waker panics while the registering lock is held.
    assert!(catch_unwind(AssertUnwindSafe(|| atomic_waker.register(&good))).is_err());

    atomic_waker.wake();
    assert_eq!(wakes.load(Ordering::SeqCst), 1);

    // Dropping the original waker panics as well.
    assert!(catch_unwind(AssertUnwindSafe(move || drop(bad))).is_err());
}
