//! Where the files of the Code slot are read: a child process of the app (FUG-714). This crate says what is asked and
//! takes the answer; the app installs who runs the child, as it does for diagrams. With none installed a file stays
//! plain: it is never parsed in the app's own process.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};

/// Why the child gave no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColourStop {
    TooSlow,
    TooMuchMemory,
    Failed,
}

/// Takes the answer; `false` for one that cannot be right, which ends the child.
pub type ColourAnswer = Box<dyn FnOnce(Result<Vec<u8>, ColourStop>) -> bool + Send>;
/// The request, what takes its answer and the flag that says it is no longer wanted, made when its turn has come; none
/// when it already is not.
pub type ColourJob = Box<dyn FnOnce() -> Option<(Vec<u8>, ColourAnswer, Arc<AtomicBool>)> + Send>;

pub trait ColourProcess: Send + Sync {
    /// Does `job` in its turn, off the UI thread.
    fn ask(&self, job: ColourJob);
    /// Drops the jobs that wait and ends the child.
    fn stop(&self);
}

static PROCESS: OnceLock<Arc<dyn ColourProcess>> = OnceLock::new();

/// Once, at the start of the app.
pub fn install_colour_process(process: Arc<dyn ColourProcess>) {
    let _ = PROCESS.set(process);
}

/// For the vault's lock: no text waits any longer and the child that may hold one is ended.
pub fn stop_colouring() {
    if let Some(process) = PROCESS.get() {
        process.stop();
    }
}

/// `false` when the app has nothing that reads files, and the job is dropped.
#[cfg(not(test))]
pub(crate) fn ask(job: ColourJob) -> bool {
    PROCESS.get().map(|process| process.ask(job)).is_some()
}

/// In a test the child's part is done here, before `ask` returns, unless the test holds the job.
#[cfg(test)]
pub(crate) fn ask(job: ColourJob) -> bool {
    if held::refused() {
        return false;
    }
    if let Some(job) = held::hold(job) {
        held::run(job);
    }
    true
}

#[cfg(test)]
pub(crate) mod held {
    use std::cell::{Cell, RefCell};

    use super::ColourJob;

    thread_local! {
        static HELD: RefCell<Option<Vec<ColourJob>>> = const { RefCell::new(None) };
        static REFUSED: Cell<bool> = const { Cell::new(false) };
    }

    pub(super) fn hold(job: ColourJob) -> Option<ColourJob> {
        HELD.with(|held| match held.borrow_mut().as_mut() {
            Some(held) => {
                held.push(job);
                None
            }
            None => Some(job),
        })
    }

    /// On a thread with the child's stack.
    pub(crate) fn run(job: ColourJob) {
        let thread = std::thread::Builder::new().stack_size(64 * 1024 * 1024).spawn(move || {
            if let Some((request, answer, _)) = job() {
                answer(Ok(crate::code_parse::answer_colour_request(&request)));
            }
        });
        drop(thread.map(std::thread::JoinHandle::join));
    }

    /// From now on nothing takes this test's jobs, as in an app that could not say what its own program is.
    pub(crate) fn refuse() {
        REFUSED.set(true);
    }

    pub(super) fn refused() -> bool {
        REFUSED.get()
    }

    /// From now on the jobs of this test wait here.
    pub(crate) fn start() {
        HELD.with(|held| *held.borrow_mut() = Some(Vec::new()));
    }

    pub(crate) fn take() -> Vec<ColourJob> {
        HELD.with(|held| held.borrow_mut().as_mut().map(std::mem::take).unwrap_or_default())
    }
}
