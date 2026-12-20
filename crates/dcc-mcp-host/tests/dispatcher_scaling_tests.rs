//! Regression and high-concurrency stress tests for `dcc-mcp-host` (`R2-Rob-35`).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

use dcc_mcp_host::{
    BlockingDispatcher, DEFAULT_QUEUE_CAPACITY, DccDispatcher, DccDispatcherExt, DispatchError,
    QueueDispatcher,
};

struct NoopWaker;

impl Wake for NoopWaker {
    fn wake(self: Arc<Self>) {}
}

fn poll_once<F: std::future::Future + Unpin>(fut: &mut F) -> Poll<F::Output> {
    let waker = Waker::from(Arc::new(NoopWaker));
    let mut cx = Context::from_waker(&waker);
    std::pin::Pin::new(fut).poll(&mut cx)
}

#[test]
fn tick_budget_preserves_fifo_and_cancellation_during_a_concurrent_post() {
    let d = QueueDispatcher::with_capacity(2);
    let producer = d.clone();
    let mut first = d.post(move || {
        // Refill the one released slot while the tick is executing its first callback.
        std::thread::spawn(move || producer.post(|| "later"))
            .join()
            .unwrap()
    });
    let mut queued = d.post(|| "queued");

    assert_eq!(d.tick(0).jobs_executed, 0);
    assert_eq!(d.pending(), 2);
    let outcome = d.tick(1);
    assert_eq!(outcome.jobs_executed, 1);
    assert!(outcome.more_pending);
    let Poll::Ready(Ok(mut later)) = poll_once(&mut first) else {
        panic!("the first callback should have returned the new handle");
    };
    assert!(poll_once(&mut queued).is_pending());
    assert!(poll_once(&mut later).is_pending());
    assert_eq!(d.pending(), 2);

    assert_eq!(d.tick(1).jobs_executed, 1);
    assert!(matches!(poll_once(&mut queued), Poll::Ready(Ok("queued"))));
    assert!(poll_once(&mut later).is_pending());
    d.shutdown();
    assert!(matches!(
        poll_once(&mut later),
        Poll::Ready(Err(DispatchError::Shutdown))
    ));
    assert_eq!(d.pending(), 0);
    assert_eq!(d.stats().total_dequeued, 2);
}

#[tokio::test]
async fn tick_budget_includes_the_job_that_wakes_a_blocking_dispatcher() {
    let d = BlockingDispatcher::new();
    let mut waiting = Box::pin(d.tick_blocking(1, Duration::from_secs(5)));
    // Enter the empty-queue receive path before making both jobs ready.
    assert!(poll_once(&mut waiting).is_pending());
    let mut first = d.post(|| 1);
    let mut next = d.post(|| 2);

    let outcome = waiting.await;
    assert_eq!(outcome.jobs_executed, 1);
    assert!(outcome.more_pending);
    assert!(matches!(poll_once(&mut first), Poll::Ready(Ok(1))));
    assert!(poll_once(&mut next).is_pending());
    assert_eq!(d.pending(), 1);

    let last = d.tick_blocking(1, Duration::ZERO).await;
    assert_eq!(last.jobs_executed, 1);
    assert!(!last.more_pending);
    assert!(matches!(poll_once(&mut next), Poll::Ready(Ok(2))));
}

#[test]
fn dyn_dispatcher_post_from_non_tokio_thread_resolves_without_runtime() {
    let dispatcher: Arc<dyn DccDispatcher> = Arc::new(QueueDispatcher::new());
    const BURST: usize = 200;

    // Post a burst from a plain OS thread with NO active Tokio runtime.
    let d_post = dispatcher.clone();
    let handles = std::thread::spawn(move || {
        assert!(tokio::runtime::Handle::try_current().is_err());
        let mut out = Vec::with_capacity(BURST);
        for i in 0..BURST {
            out.push(d_post.post(move || i * 3 + 1));
        }
        let panic_handle = d_post.post(|| -> usize { panic!("non-tokio panic") });
        (out, panic_handle)
    })
    .join()
    .unwrap();

    let (mut ok_handles, mut panic_handle) = handles;

    // Tick synchronously on the main thread and poll PostHandles directly
    // without building any Tokio runtime.
    let outcome = dispatcher.tick(BURST + 16);
    assert_eq!(outcome.jobs_executed, BURST + 1);
    assert_eq!(outcome.jobs_panicked, 1);

    for (i, h) in ok_handles.iter_mut().enumerate() {
        match poll_once(h) {
            Poll::Ready(Ok(val)) => assert_eq!(val, i * 3 + 1),
            other => panic!("expected Ready(Ok), got {other:?}"),
        }
    }
    match poll_once(&mut panic_handle) {
        Poll::Ready(Err(DispatchError::Panic(msg))) => {
            assert!(msg.contains("non-tokio panic"), "unexpected panic: {msg}");
        }
        other => panic!("expected Ready(Err(Panic)), got {other:?}"),
    }

    // Shutdown case from outside Tokio as well.
    let mut shutdown_handle = dispatcher.post(|| 42_usize);
    dispatcher.shutdown();
    match poll_once(&mut shutdown_handle) {
        Poll::Ready(Err(DispatchError::Shutdown)) => {}
        other => panic!("expected Ready(Err(Shutdown)), got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn default_dispatchers_enforce_finite_default_capacity() {
    let qd = QueueDispatcher::new();
    assert_eq!(qd.stats().capacity, Some(DEFAULT_QUEUE_CAPACITY));

    let mut handles = Vec::with_capacity(DEFAULT_QUEUE_CAPACITY);
    for i in 0..DEFAULT_QUEUE_CAPACITY {
        handles.push(qd.post(move || i));
    }
    assert_eq!(qd.pending(), DEFAULT_QUEUE_CAPACITY);

    let overflow = qd.post(|| 999_999_usize);
    match overflow.await.unwrap_err() {
        DispatchError::QueueOverloaded {
            depth,
            capacity,
            retry_after_secs,
        } => {
            assert_eq!(capacity, DEFAULT_QUEUE_CAPACITY);
            assert_eq!(depth, DEFAULT_QUEUE_CAPACITY);
            assert!(retry_after_secs >= 1);
        }
        other => panic!("expected QueueOverloaded, got {other:?}"),
    }

    // Draining frees capacity for new work.
    let drained = qd.tick(DEFAULT_QUEUE_CAPACITY + 1);
    assert_eq!(drained.jobs_executed, DEFAULT_QUEUE_CAPACITY);
    assert_eq!(qd.pending(), 0);
    for (i, h) in handles.into_iter().enumerate() {
        assert_eq!(h.await.unwrap(), i);
    }
    let extra = qd.post(|| 7_usize);
    assert_eq!(qd.tick(1).jobs_executed, 1);
    assert_eq!(extra.await.unwrap(), 7);

    // BlockingDispatcher::new() shares the same default finite cap.
    let bd = BlockingDispatcher::new();
    assert_eq!(bd.stats().capacity, Some(DEFAULT_QUEUE_CAPACITY));
    let mut b_handles = Vec::with_capacity(DEFAULT_QUEUE_CAPACITY);
    for i in 0..DEFAULT_QUEUE_CAPACITY {
        b_handles.push(bd.post(move || i));
    }
    let bd_overflow = bd.post(|| 1_usize);
    assert!(matches!(
        bd_overflow.await,
        Err(DispatchError::QueueOverloaded {
            capacity: DEFAULT_QUEUE_CAPACITY,
            ..
        })
    ));
    let outcome = bd
        .tick_blocking(DEFAULT_QUEUE_CAPACITY + 1, Duration::from_millis(50))
        .await;
    assert_eq!(outcome.jobs_executed, DEFAULT_QUEUE_CAPACITY);
    for (i, h) in b_handles.into_iter().enumerate() {
        assert_eq!(h.await.unwrap(), i);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_capacity_race_never_overshoots() {
    const CAP: usize = 16;
    const THREADS: usize = 16;
    const PER_THREAD: usize = 200;

    let d = Arc::new(QueueDispatcher::with_capacity(CAP));
    let max_observed_pending = Arc::new(AtomicUsize::new(0));
    let accepted = Arc::new(AtomicUsize::new(0));
    let rejected = Arc::new(AtomicUsize::new(0));

    let mut join_handles = Vec::with_capacity(THREADS);
    for _ in 0..THREADS {
        let d = d.clone();
        let max_observed = max_observed_pending.clone();
        let accepted = accepted.clone();
        let rejected = rejected.clone();
        join_handles.push(std::thread::spawn(move || {
            let mut local_handles = Vec::with_capacity(PER_THREAD);
            for i in 0..PER_THREAD {
                let h = d.post(move || i);
                let pending = d.pending();
                max_observed.fetch_max(pending, Ordering::Relaxed);
                local_handles.push(h);
            }
            for mut h in local_handles {
                match poll_once(&mut h) {
                    Poll::Ready(Err(DispatchError::QueueOverloaded { .. })) => {
                        rejected.fetch_add(1, Ordering::Relaxed);
                    }
                    Poll::Pending => {
                        accepted.fetch_add(1, Ordering::Relaxed);
                    }
                    other => panic!("unexpected state before tick: {other:?}"),
                }
            }
        }));
    }

    for j in join_handles {
        j.join().unwrap();
    }

    assert!(
        max_observed_pending.load(Ordering::Relaxed) <= CAP,
        "pending overshot capacity {CAP}"
    );
    assert_eq!(accepted.load(Ordering::Relaxed), CAP);
    assert_eq!(rejected.load(Ordering::Relaxed), THREADS * PER_THREAD - CAP);

    let stats = d.stats();
    assert_eq!(stats.pending, CAP);
    assert_eq!(stats.total_enqueued, CAP as u64);
    assert_eq!(stats.total_rejected, (THREADS * PER_THREAD - CAP) as u64);

    let tick_out = d.tick(CAP + 4);
    assert_eq!(tick_out.jobs_executed, CAP);
    assert_eq!(d.pending(), 0);
}
