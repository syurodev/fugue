//! The memory of the commands: those answered, and those under way, which a repeat waits for.

use std::collections::hash_map::RandomState;
use std::collections::{HashMap, VecDeque};
use std::hash::{BuildHasher, Hash, Hasher};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fugue_platform::errcode::{expose, Code, Error};
use tokio::sync::watch;

use crate::store::Meta;

/// The commands whose answers are remembered.
const CAPACITY: usize = 1024;

#[derive(Clone)]
pub(crate) enum Answer {
    Put(Meta),
    Deleted,
}

pub(crate) type Fingerprint = [u64; 2];

/// What the repeats of a command under way are told when it ends.
type Outcome = Result<Answer, (Code, String)>;

#[derive(Default)]
struct Memory {
    /// Oldest first.
    answered: VecDeque<(String, Fingerprint, Answer)>,
    /// One per command under way, so as many as there are callers.
    running: HashMap<String, (Fingerprint, watch::Receiver<Option<Outcome>>)>,
}

#[derive(Default)]
pub(crate) struct Dedup {
    /// The keys of the fingerprints, random for each run of the host.
    keys: [RandomState; 2],
    memory: Arc<Mutex<Memory>>,
}

fn lock(memory: &Mutex<Memory>) -> MutexGuard<'_, Memory> {
    memory.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What to do with a command.
pub(crate) enum Claimed {
    Answered(Answer),
    Running(Running),
    /// Nobody has run it: it is this caller's to run.
    Ours(Claim),
}

/// A command under way.
pub(crate) struct Running(watch::Receiver<Option<Outcome>>);

impl Running {
    /// The answer of the first. `None` when that one ended with no answer, so that the command is
    /// free again.
    pub(crate) async fn answer(mut self) -> Option<Result<Answer, Error>> {
        let outcome = self.0.wait_for(Option::is_some).await.ok()?.clone()?;
        Some(outcome.map_err(|(code, message)| Error::new(code, message)))
    }
}

/// The right to run one command. Dropped without [`Claim::settle`] the command is free again: it
/// did not start, or it panicked, possibly after its write.
pub(crate) struct Claim {
    memory: Arc<Mutex<Memory>>,
    command_id: String,
    fingerprint: Fingerprint,
    done: watch::Sender<Option<Outcome>>,
}

impl Claim {
    /// Remembers an answer, forgets a failure, and gives either to the repeats that wait.
    pub(crate) fn settle(self, outcome: &Result<Answer, Error>) {
        let mut memory = lock(&self.memory);
        memory.running.remove(&self.command_id);
        if let Ok(answer) = outcome {
            if memory.answered.len() >= CAPACITY {
                memory.answered.pop_front();
            }
            memory.answered.push_back((self.command_id.clone(), self.fingerprint, answer.clone()));
        }
        self.done.send_replace(Some(match outcome {
            Ok(answer) => Ok(answer.clone()),
            Err(error) => Err(expose(error)),
        }));
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        // A settled claim is off the list, and the entry there now is another's.
        if self.done.borrow().is_none() {
            lock(&self.memory).running.remove(&self.command_id);
        }
    }
}

impl Dedup {
    /// What tells a replayed command from a different one, without keeping the value. Each part
    /// is prefixed with its length.
    pub(crate) fn fingerprint(&self, parts: &[&[u8]]) -> Fingerprint {
        self.keys.each_ref().map(|key| {
            let mut hash = key.build_hasher();
            parts.iter().for_each(|part| part.hash(&mut hash));
            hash.finish()
        })
    }

    /// Refuses a command id that stands for another command, answered or under way.
    pub(crate) fn claim(&self, command_id: &str, fingerprint: Fingerprint) -> Result<Claimed, Error> {
        let other = || Err(Error::new(Code::InvalidArgument, "command_id was already used for a different secret command"));
        let mut memory = lock(&self.memory);
        if let Some((_, held, answer)) = memory.answered.iter().find(|e| e.0 == command_id) {
            return if *held == fingerprint { Ok(Claimed::Answered(answer.clone())) } else { other() };
        }
        if let Some((held, done)) = memory.running.get(command_id) {
            return if *held == fingerprint { Ok(Claimed::Running(Running(done.clone()))) } else { other() };
        }
        let (done, seen) = watch::channel(None);
        memory.running.insert(command_id.to_owned(), (fingerprint, seen));
        Ok(Claimed::Ours(Claim { memory: Arc::clone(&self.memory), command_id: command_id.to_owned(), fingerprint, done }))
    }
}
