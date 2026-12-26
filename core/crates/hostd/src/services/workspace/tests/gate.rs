//! The stand-in for a file system that does not answer.

use std::sync::{mpsc, Mutex};

use tokio::sync::oneshot;

use super::super::lock;
use super::BOUND;

/// Stands for a workspace whose ID is not known yet.
pub(crate) const ANY: &str = "*";

/// A file system that does not answer: the next thread that touches the files of a workspace
/// stops until its [`Stuck`] is dropped.
#[derive(Default)]
pub(crate) struct Hang(Mutex<Vec<Arm>>);

struct Arm {
    id: String,
    /// Touches of `id` that pass first.
    pass: usize,
    reached: oneshot::Sender<()>,
    release: mpsc::Receiver<()>,
}

pub(crate) struct Stuck {
    reached: Option<oneshot::Receiver<()>>,
    _release: mpsc::Sender<()>,
}

impl Stuck {
    /// Waits for the thread to stop.
    pub(crate) async fn reached(&mut self) {
        tokio::time::timeout(BOUND, self.reached.take().unwrap()).await.unwrap().unwrap();
    }
}

impl Hang {
    pub(crate) fn arm(&self, id: &str, pass: usize) -> Stuck {
        let (reached, stopped) = oneshot::channel();
        let (release, released) = mpsc::channel();
        lock(&self.0).push(Arm { id: id.to_owned(), pass, reached, release: released });
        Stuck { reached: Some(stopped), _release: release }
    }

    pub(crate) fn touched(&self, id: &str) {
        let arm = {
            let mut arms = lock(&self.0);
            match arms.iter().position(|arm| arm.id == id || arm.id == ANY) {
                Some(at) if arms[at].pass == 0 => Some(arms.remove(at)),
                Some(at) => {
                    arms[at].pass -= 1;
                    None
                }
                None => None,
            }
        };
        if let Some(arm) = arm {
            let _told = arm.reached.send(());
            // Ends with an error when the test drops its side, a test that failed included.
            let _released = arm.release.recv();
        }
    }
}
