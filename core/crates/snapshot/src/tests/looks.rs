//! The limit on the calls that may never return.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::time::timeout;

use crate::looks::{Look, Looks, AT_ONCE};

/// A look that returns only when told to, as one on a hung mount; its caller has given up.
async fn hang(looks: &Arc<Looks>, dir: &Path) -> std::sync::mpsc::Sender<()> {
    let (release, held) = std::sync::mpsc::channel::<()>();
    let (entered, running) = tokio::sync::oneshot::channel();
    let (looks, dir) = (Arc::clone(looks), dir.to_path_buf());
    let call = tokio::spawn(async move {
        let _ = looks
            .run(Look::Read, &dir, move || {
                let _ = entered.send(());
                let _ = held.recv();
            })
            .await;
    });
    running.await.unwrap();
    call.abort();
    release
}

#[tokio::test]
async fn a_directory_whose_look_is_out_gets_no_second_one() {
    let looks = Arc::new(Looks::new(Duration::from_millis(200)));
    let release = hang(&looks, Path::new("/hung")).await;
    let ran = Arc::new(AtomicBool::new(false));
    let second = |ran: &Arc<AtomicBool>| {
        let ran = Arc::clone(ran);
        move || ran.store(true, Ordering::SeqCst)
    };
    // Its caller gave up, and the look is still out: the next one waits and does not start.
    assert!(timeout(Duration::from_millis(50), looks.run(Look::Read, Path::new("/hung"), second(&ran))).await.is_err());
    looks.run(Look::Read, Path::new("/other"), || {}).await.unwrap();
    // Out for too long: refused without a wait.
    tokio::time::pause();
    tokio::time::advance(Duration::from_millis(200)).await;
    assert!(looks.run(Look::Read, Path::new("/hung"), second(&ran)).await.is_err());
    assert!(!ran.load(Ordering::SeqCst));
    tokio::time::resume();
    release.send(()).unwrap();
    while looks.run(Look::Read, Path::new("/hung"), || {}).await.is_err() {
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn looks_that_do_not_return_are_bounded_together() {
    let looks = Arc::new(Looks::new(Duration::from_secs(60)));
    let mut releases = Vec::new();
    for n in 0..AT_ONCE {
        releases.push(hang(&looks, Path::new(&format!("/hung/{n}"))).await);
    }
    assert!(timeout(Duration::from_millis(50), looks.run(Look::Read, Path::new("/one-more"), || {})).await.is_err());
    releases.pop().unwrap().send(()).unwrap();
    looks.run(Look::Read, Path::new("/one-more"), || {}).await.unwrap();
}
