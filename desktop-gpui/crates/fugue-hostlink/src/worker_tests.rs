//! What the link does after a connection, on the paused clock: the loop is run against a scripted host.

use std::collections::VecDeque;

use tokio::sync::mpsc::{channel, unbounded_channel};

use super::*;

/// What one dial comes to.
enum Dial {
    /// It connects, holds for this long, and is lost.
    Lost(u64),
    Fails(LinkError),
}

/// Runs the loop over `dials`, then quits it: the seconds from the start at which each dial was made. A loop that
/// stops dialling on its own leaves the list short.
async fn dialled(dials: Vec<Dial>) -> Vec<u64> {
    let (_commands, receiver) = unbounded_channel::<Command>();
    let (updates, _seen) = channel(64);
    let started = now();
    let mut dials = VecDeque::from(dials);
    let mut at = Vec::new();
    let host = async |_: &mut UnboundedReceiver<Command>, _: &Updates, _: &mut Vec<String>| {
        at.push(now().duration_since(started).as_secs());
        match dials.pop_front() {
            Some(Dial::Lost(held)) => {
                let came_up = now();
                tokio::time::sleep(Duration::from_secs(held)).await;
                Ok((came_up, Exit::Lost))
            }
            Some(Dial::Fails(err)) => Err(err),
            None => Ok((now(), Exit::Quit)),
        }
    };
    let run = drive(host, Router::default(), agent_link::Wanted::default(), receiver, Updates::new(updates));
    let _ = tokio::time::timeout(Duration::from_secs(3600), run).await;
    at
}

#[tokio::test(start_paused = true)]
async fn a_lost_connection_is_dialled_again_until_one_connects_however_the_dials_fail() {
    let fail = || Dial::Fails(LinkError::Unavailable);
    let at = dialled(vec![Dial::Lost(0), fail(), fail(), fail()]).await;
    assert_eq!(at, [0, 1, 3, 5, 7]);
}

#[tokio::test(start_paused = true)]
async fn losses_close_together_never_use_the_dials_up() {
    let at = dialled((0..6).map(|_| Dial::Lost(0)).collect()).await;
    assert_eq!(at, [0, 1, 3, 5, 7, 9, 11], "a real death after these is still dialled, and soon");
}

#[tokio::test(start_paused = true)]
async fn a_first_connection_that_fails_is_left_to_the_user() {
    assert_eq!(dialled(vec![Dial::Fails(LinkError::Unavailable)]).await, [0]);
}
