//! The threads that parse the files of the Code slot: two, for the whole client, each with a deep stack. A grammar
//! walks a nested text by calling itself, and a thread gets 2 MiB when not told, a quarter of the UI thread's.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};

/// Parses at one time. A running one cannot be stopped from outside, only by its own time limit, and counts until then.
pub(crate) const WORKERS: usize = 2;
pub(crate) const STACK: usize = 64 * 1024 * 1024;

pub(crate) type Job = Box<dyn FnOnce() + Send>;

fn work(jobs: &Mutex<Receiver<Job>>) {
    loop {
        // The lock is held while waiting for a job, not while doing it.
        let job = jobs.lock().unwrap_or_else(PoisonError::into_inner).recv();
        let Ok(job) = job else { return };
        job();
    }
}

fn workers() -> Sender<Job> {
    let (jobs, next) = channel();
    let next = Arc::new(Mutex::new(next));
    for _ in 0..WORKERS {
        let next = next.clone();
        let thread = std::thread::Builder::new().name("colours".into()).stack_size(STACK);
        // With no thread at all the jobs are dropped, which leaves the files plain.
        drop(thread.spawn(move || work(&next)));
    }
    jobs
}

/// Does `job` on one of the workers, in its turn.
#[cfg(not(test))]
pub(crate) fn run(job: Job) {
    static WORKING: std::sync::OnceLock<Sender<Job>> = std::sync::OnceLock::new();
    drop(WORKING.get_or_init(workers).send(job));
}

/// In a test a job is done before `run` returns, on a thread like a worker's, unless the test holds it.
#[cfg(test)]
pub(crate) fn run(job: Job) {
    if let Some(job) = held::hold(job) {
        let thread = std::thread::Builder::new().stack_size(STACK).spawn(job);
        drop(thread.map(std::thread::JoinHandle::join));
    }
}

#[cfg(test)]
pub(crate) mod held {
    use std::cell::RefCell;

    use super::Job;

    thread_local! {
        static HELD: RefCell<Option<Vec<Job>>> = const { RefCell::new(None) };
    }

    pub(super) fn hold(job: Job) -> Option<Job> {
        HELD.with(|held| match held.borrow_mut().as_mut() {
            Some(held) => {
                held.push(job);
                None
            }
            None => Some(job),
        })
    }

    /// From now on the jobs of this test wait here.
    pub(crate) fn start() {
        HELD.with(|held| *held.borrow_mut() = Some(Vec::new()));
    }

    pub(crate) fn take() -> Vec<Job> {
        HELD.with(|held| held.borrow_mut().as_mut().map(std::mem::take).unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use super::*;

    /// The workers are few, not the caller's thread, and have room for a call chain the UI thread has no room for.
    #[test]
    fn a_job_runs_on_one_of_two_named_workers_with_a_deep_stack() {
        fn deep(left: u32) -> u64 {
            let room = [left as u8; 1024];
            std::hint::black_box(&room);
            if left == 0 {
                0
            } else {
                deep(left - 1) + u64::from(room[0])
            }
        }
        let jobs = workers();
        let (said, heard) = channel();
        for _ in 0..2 * WORKERS {
            let said = said.clone();
            let job: Job = Box::new(move || {
                // 16 MiB of frames: more than the 2 MiB and the 8 MiB stacks hold.
                std::hint::black_box(deep(16 * 1024));
                let thread = std::thread::current();
                drop(said.send((thread.name().map(str::to_owned), thread.id())));
            });
            drop(jobs.send(job));
        }
        drop(said);
        let done: Vec<_> = heard.iter().collect();
        assert_eq!(done.len(), 2 * WORKERS);
        assert!(done.iter().all(|(name, _)| name.as_deref() == Some("colours")));
        let threads: std::collections::HashSet<_> = done.iter().map(|(_, id)| id).collect();
        assert!(threads.len() <= WORKERS);
    }
}
