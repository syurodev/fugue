use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

const ID: [u8; 32] = [1; 32];
const MEANING: [u8; 32] = [2; 32];

fn counted(runs: &Arc<AtomicUsize>, result: Result<(), Error>) -> impl Future<Output = Result<(), Error>> + Send + 'static {
    let runs = Arc::clone(runs);
    async move {
        runs.fetch_add(1, Ordering::SeqCst);
        result
    }
}

#[tokio::test(start_paused = true)]
async fn a_success_answers_its_retries_until_it_is_forgotten() {
    let (replay, runs) = (Replay::new([0; 32]), Arc::new(AtomicUsize::new(0)));
    replay.run(ID, MEANING, counted(&runs, Ok(()))).await.unwrap();
    replay.run(ID, MEANING, counted(&runs, Ok(()))).await.unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    let other = replay.run(ID, [3; 32], counted(&runs, Ok(()))).await.unwrap_err();
    assert_eq!(other.code(), Code::InvalidArgument);
    tokio::time::advance(RETENTION + Duration::from_secs(1)).await;
    replay.run(ID, [3; 32], counted(&runs, Ok(()))).await.unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_failure_is_judged_again() {
    let (replay, runs) = (Replay::new([0; 32]), Arc::new(AtomicUsize::new(0)));
    let refused = Error::new(Code::InteractionNotFound, "interaction request not found");
    let first = replay.run(ID, MEANING, counted(&runs, Err(refused))).await.unwrap_err();
    assert_eq!(first.code(), Code::InteractionNotFound);
    replay.run(ID, MEANING, counted(&runs, Ok(()))).await.unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_caller_that_goes_away_does_not_stop_the_answer() {
    let replay = Replay::new([0; 32]);
    let (go, wait) = tokio::sync::oneshot::channel::<()>();
    let (done, finished) = tokio::sync::oneshot::channel::<()>();
    let work = async move {
        wait.await.map_err(|_| lost())?;
        done.send(()).map_err(|()| lost())
    };
    let mut call = Box::pin(replay.run(ID, MEANING, work));
    assert!(futures::poll!(call.as_mut()).is_pending());
    drop(call);
    go.send(()).unwrap();
    finished.await.unwrap();
}

#[tokio::test]
async fn an_answer_that_panicked_is_forgotten() {
    async fn panics() -> Result<(), Error> {
        panic!("an answer that panics")
    }
    let (replay, runs) = (Replay::new([0; 32]), Arc::new(AtomicUsize::new(0)));
    assert_eq!(replay.run(ID, MEANING, panics()).await.unwrap_err().code(), Code::Internal);
    replay.run(ID, MEANING, counted(&runs, Ok(()))).await.unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_clearing_forgets_answered_and_running_commands() {
    let (replay, runs) = (Replay::new([0; 32]), Arc::new(AtomicUsize::new(0)));
    replay.run(ID, MEANING, counted(&runs, Ok(()))).await.unwrap();
    replay.clear();
    let (go, wait) = tokio::sync::oneshot::channel::<()>();
    let held = async move { wait.await.map_err(|_| lost()) };
    let mut running = Box::pin(replay.run(ID, [3; 32], held));
    assert!(futures::poll!(running.as_mut()).is_pending());
    replay.clear();
    replay.run(ID, MEANING, counted(&runs, Ok(()))).await.unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 2);
    // The run from before the clearing settles nothing of the one that took its place.
    go.send(()).unwrap();
    running.await.unwrap();
    replay.run(ID, MEANING, counted(&runs, Ok(()))).await.unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 2);
}
