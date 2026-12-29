//! The open store: one thread that owns the connection and the data directory lock and runs the
//! queries in the order they arrive, as the Go host's single connection does.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::IdGenerator;
use rusqlite::Connection;
use tokio::sync::{mpsc, oneshot, watch, OwnedSemaphorePermit, Semaphore};

use crate::host::{self, HostIncarnation};
use crate::lock::DirLock;
use crate::{backup, db, migrate};

/// Calls that may be queued or running; further callers wait for a place.
const QUEUE: usize = 64;

/// A queued call. It returns whether the connection may still be used.
pub(crate) type Job = Box<dyn FnOnce(&mut Connection) -> bool + Send>;

/// The store of one host process.
pub struct Store {
    data_dir: PathBuf,
    incarnation: HostIncarnation,
    /// `None` once [`Store::close`] was called.
    jobs: Mutex<Option<mpsc::UnboundedSender<Job>>>,
    /// Bounds the queue. A place is taken before a job is sent and travels with it, so a caller
    /// that waits for one holds no sender.
    places: Arc<Semaphore>,
    /// Closes when the thread has closed the database and released the lock.
    done: watch::Receiver<()>,
}

impl Store {
    /// Locks `data_dir`, opens `fugue.db`, applies the pending migrations and records a new host
    /// incarnation. When a host that was not a Rust one wrote the database last, it is copied to
    /// `backups` first, and the open fails if that cannot be done. It blocks, so it belongs to
    /// the start of the host.
    pub fn open(data_dir: &Path, clock: &dyn Clock, ids: &dyn IdGenerator) -> Result<Self, Error> {
        Self::open_saying(data_dir, clock, ids, &|_| {})
    }

    /// [`Store::open`], with what takes long said to `say` as it starts and ends, and what is given
    /// up of a restore that was stopped.
    pub fn open_saying(data_dir: &Path, clock: &dyn Clock, ids: &dyn IdGenerator, say: &dyn Fn(&str)) -> Result<Self, Error> {
        let lock = DirLock::acquire(data_dir)?;
        let incarnation_id = ids.new_id().map_err(|err| Error::wrap(Code::Internal, "generate host incarnation id", err))?;
        backup::recover(lock.dir().path(), say)?;
        let around = backup::Surroundings::of_disk(say);
        let mut conn = db::open(lock.dir(), |conn| backup::before_first_write(lock.dir(), conn, &incarnation_id, &around))?;
        if db::rolls_back(&conn) {
            say("the database stays on its rollback journal: a write-ahead log cannot be had now");
        }
        migrate::run(&mut conn, clock, &migrate::built_in()?)?;
        let incarnation = host::acquire(&mut conn, clock, incarnation_id)?;
        let data_dir = lock.data_dir().to_path_buf();
        let (jobs, queue) = mpsc::unbounded_channel();
        let (finished, done) = watch::channel(());
        thread::Builder::new()
            .name("storage".to_owned())
            .spawn(move || {
                serve(conn, queue);
                // Only now: the database is closed, so another host may have the directory.
                drop(lock);
                drop(finished);
            })
            .map_err(|err| Error::wrap(Code::Internal, "start the storage thread", err))?;
        let places = Arc::new(Semaphore::new(QUEUE));
        Ok(Self { data_dir, incarnation, jobs: Mutex::new(Some(jobs)), places, done })
    }

    /// The canonical data directory.
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// The incarnation this store recorded when it opened.
    pub fn incarnation(&self) -> &HostIncarnation {
        &self.incarnation
    }

    /// Runs `work` on the database and returns its result. Once queued it runs to its end even if
    /// this future is dropped, and [`Store::close`] waits for it. A transaction `work` leaves
    /// open is rolled back. A closed store is `unavailable`. So is one whose connection could not
    /// roll back: it keeps the directory lock until it is closed or dropped.
    ///
    /// A caller that stops waiting does not cancel a queued call: it runs and may commit, so the
    /// outcome of a dropped or timed out call is unknown.
    pub async fn call<T, F>(&self, work: F) -> Result<T, Error>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T, Error> + Send + 'static,
    {
        let (reply, result) = oneshot::channel();
        // The caller may be gone.
        self.submit(job(move |outcome| drop(reply.send(outcome)), work)).await?;
        result.await.map_err(|_| closed())?
    }

    /// [`Store::call`] for a synchronous port, such as the vault's keyring store. It blocks the
    /// calling thread without the async runtime, so it is safe on any thread but the store's own:
    /// never call it from inside a call. A full queue is `unavailable`. A call that has not
    /// started after `deadline` is dropped unrun and is `deadline_exceeded`; one that has started
    /// is waited for, so its outcome is always known.
    pub fn call_blocking<T, F>(&self, deadline: Duration, work: F) -> Result<T, Error>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T, Error> + Send + 'static,
    {
        let place = Arc::clone(&self.places).try_acquire_owned().map_err(|_| closed_or_full(&self.places))?;
        // Taken by whichever comes first: the call starting, or the caller giving up.
        let claimed = Arc::new(AtomicBool::new(false));
        let taken = Arc::clone(&claimed);
        let (reply, result) = std::sync::mpsc::sync_channel(1);
        self.send(
            place,
            job(
                move |outcome| drop(reply.send(outcome)),
                move |conn| {
                    if taken.swap(true, Ordering::AcqRel) {
                        return Err(closed());
                    }
                    work(conn)
                },
            ),
        )?;
        match result.recv_timeout(deadline) {
            Ok(outcome) => outcome,
            Err(RecvTimeoutError::Timeout) if !claimed.swap(true, Ordering::AcqRel) => {
                Err(Error::new(Code::DeadlineExceeded, "the store did not start the call in time"))
            }
            Err(_) => result.recv().map_err(|_| closed())?,
        }
    }

    pub(crate) async fn submit(&self, job: Job) -> Result<(), Error> {
        let place = Arc::clone(&self.places).acquire_owned().await.map_err(|_| closed())?;
        self.send(place, job)
    }

    fn send(&self, place: OwnedSemaphorePermit, job: Job) -> Result<(), Error> {
        let job: Job = Box::new(move |conn| {
            let _place = place;
            job(conn)
        });
        let jobs = self.jobs.lock().unwrap_or_else(PoisonError::into_inner);
        jobs.as_ref().and_then(|jobs| jobs.send(job).ok()).ok_or_else(closed)
    }

    /// Refuses new calls and waits up to `deadline` for the queued ones, the database to close and
    /// the lock to be released. On `deadline_exceeded` a call is still running and the lock stays
    /// held; closing again waits for it.
    pub async fn close(&self, deadline: Duration) -> Result<(), Error> {
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner).take();
        self.places.close();
        let mut done = self.done.clone();
        // `changed` only returns an error here: nothing is ever sent.
        tokio::time::timeout(deadline, async move { while done.changed().await.is_ok() {} })
            .await
            .map_err(|_| Error::new(Code::DeadlineExceeded, "a storage call is still running"))
    }
}

/// Runs `work` on the connection, hands its outcome to `reply` and rolls back what it left open.
fn job<T, F>(reply: impl FnOnce(Result<T, Error>) + Send + 'static, work: F) -> Job
where
    F: FnOnce(&mut Connection) -> Result<T, Error> + Send + 'static,
{
    Box::new(move |conn| {
        // The panic value may hold a secret and is dropped with the payload.
        let outcome =
            catch_unwind(AssertUnwindSafe(|| work(conn))).unwrap_or_else(|_| Err(Error::new(Code::Internal, "storage call panicked")));
        let usable = conn.is_autocommit() || conn.execute_batch("ROLLBACK").is_ok();
        reply(outcome);
        usable
    })
}

fn closed_or_full(places: &Semaphore) -> Error {
    if places.is_closed() {
        closed()
    } else {
        Error::new(Code::Unavailable, "the store is busy")
    }
}

fn closed() -> Error {
    Error::new(Code::Unavailable, "the store is closed")
}

/// Runs calls until every sender is gone and the queue is empty. A connection that could not roll
/// back is closed, and the calls queued then and later are dropped unrun, so their callers see a
/// closed store. It returns, and the lock is released, only when the store lets go of the queue.
fn serve(mut conn: Connection, mut queue: mpsc::UnboundedReceiver<Job>) {
    // A host that was killed between a removal and the emptying of its log left it to this one.
    let _owed = db::erase_log(&conn);
    while let Some(job) = queue.blocking_recv() {
        // A panic outside the call's own guard leaves the connection in an unknown state.
        if !catch_unwind(AssertUnwindSafe(|| job(&mut conn))).unwrap_or(false) {
            break;
        }
        db::retry_erase(&conn);
    }
    // A stop leaves no log: SQLite removes the files as the last connection closes.
    let _owed = db::erase_log(&conn);
    drop(conn);
    while queue.blocking_recv().is_some() {}
}
