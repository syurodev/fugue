//! The service against a fake vendor: no process is started.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fugue_platform::errcode::{expose, Code, Error};
use fugue_platform::ids::Sequence;
use fugue_platform::redact::Secret;
use tokio::sync::{mpsc, watch, Notify};
use tokio_util::sync::CancellationToken;

use crate::{BoxFuture, Caller, Config, LoginControl, LoginService, LoginState, LoginVendor, Progress, Started};

mod codes;
mod lifecycle;

pub(crate) const APP: Caller<'static> = Caller { principal: "app", local: true };
pub(crate) const TUI: Caller<'static> = Caller { principal: "tui", local: true };
pub(crate) const SESSION: Caller<'static> = Caller { principal: "session", local: false };

/// A process the test drives.
pub(crate) struct Child {
    pub(crate) written: Mutex<Vec<String>>,
    pub(crate) stops: AtomicUsize,
    pub(crate) closed_stdin: AtomicBool,
    /// A write that has taken its code and then waits for `release`.
    pub(crate) slow_stdin: AtomicBool,
    pub(crate) release: Notify,
    /// Whether the last stop was told to kill at once.
    pub(crate) killed: AtomicBool,
    exit: watch::Sender<Option<Option<i32>>>,
    pub(crate) lines: Mutex<Option<mpsc::Sender<Secret<String>>>>,
}

impl Child {
    pub(crate) fn say(&self, line: &str) {
        let lines = self.lines.lock().unwrap();
        lines.as_ref().unwrap().try_send(Secret::new(line.to_owned())).unwrap();
    }

    /// Ends the process and then its output.
    pub(crate) fn end(&self, code: Option<i32>) {
        self.exit.send_replace(Some(code));
        self.lines.lock().unwrap().take();
    }
}

impl LoginControl for Child {
    fn write_code<'a>(&'a self, code: &'a Secret<String>) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            if self.closed_stdin.load(Ordering::SeqCst) {
                return Err(Error::new(Code::FailedPrecondition, "stdin is closed"));
            }
            self.written.lock().unwrap().push(code.reveal().clone());
            if self.slow_stdin.load(Ordering::SeqCst) {
                self.release.notified().await;
            }
            Ok(())
        })
    }

    fn exit(&self) -> BoxFuture<'_, Option<i32>> {
        let mut exit = self.exit.subscribe();
        Box::pin(async move { exit.wait_for(Option::is_some).await.ok().and_then(|held| *held).flatten() })
    }

    fn stop<'a>(&'a self, stopping: &'a CancellationToken) -> BoxFuture<'a, Result<(), Error>> {
        self.killed.store(stopping.is_cancelled(), Ordering::SeqCst);
        self.stops.fetch_add(1, Ordering::SeqCst);
        self.end(None);
        Box::pin(async { Ok(()) })
    }
}

#[derive(Default)]
pub(crate) struct Fake {
    pub(crate) children: Mutex<VecDeque<Arc<Child>>>,
    pub(crate) logged_in: AtomicBool,
    pub(crate) refuses_to_start: AtomicBool,
    pub(crate) no_code: AtomicBool,
    pub(crate) terminal: AtomicBool,
    /// The start, or the status check, lasts until the host stops.
    pub(crate) slow_start: AtomicBool,
    pub(crate) slow_status: AtomicBool,
    /// Calls that waited for the host to stop and then ended by themselves.
    pub(crate) ended: AtomicUsize,
}

impl Fake {
    pub(crate) fn child(&self) -> Arc<Child> {
        Arc::clone(self.children.lock().unwrap().back().unwrap())
    }

    /// Takes a moment after the stop, as killing a process does.
    async fn ends_at_the_stop(&self, stopping: &CancellationToken) {
        stopping.cancelled().await;
        tokio::time::sleep(Duration::from_millis(1)).await;
        self.ended.fetch_add(1, Ordering::SeqCst);
    }
}

impl LoginVendor for Fake {
    fn accepts_code(&self) -> bool {
        !self.no_code.load(Ordering::SeqCst)
    }

    fn needs_terminal(&self) -> bool {
        self.terminal.load(Ordering::SeqCst)
    }

    fn start<'a>(&'a self, stopping: &'a CancellationToken) -> BoxFuture<'a, Result<Started, Error>> {
        Box::pin(async {
            if self.slow_start.load(Ordering::SeqCst) {
                self.ends_at_the_stop(stopping).await;
                return Err(Error::new(Code::Canceled, "the start was canceled"));
            }
            if self.refuses_to_start.load(Ordering::SeqCst) {
                return Err(Error::new(Code::NotFound, "claude binary not found"));
            }
            let (send, lines) = mpsc::channel(256);
            let child = Arc::new(Child {
                written: Mutex::default(),
                stops: AtomicUsize::new(0),
                closed_stdin: AtomicBool::new(false),
                slow_stdin: AtomicBool::new(false),
                release: Notify::new(),
                killed: AtomicBool::new(false),
                exit: watch::Sender::new(None),
                lines: Mutex::new(Some(send)),
            });
            self.children.lock().unwrap().push_back(Arc::clone(&child));
            Ok(Started { lines, control: child })
        })
    }

    fn logged_in<'a>(&'a self, stopping: &'a CancellationToken) -> BoxFuture<'a, bool> {
        Box::pin(async {
            if self.slow_status.load(Ordering::SeqCst) {
                self.ends_at_the_stop(stopping).await;
                return false;
            }
            self.logged_in.load(Ordering::SeqCst)
        })
    }
}

pub(crate) struct Harness {
    pub(crate) service: Arc<LoginService>,
    pub(crate) vendor: Arc<Fake>,
    events: mpsc::UnboundedReceiver<Progress>,
}

impl Harness {
    pub(crate) fn new() -> Self {
        let vendor = Arc::new(Fake::default());
        let mut vendors: HashMap<String, Option<Arc<dyn LoginVendor>>> = HashMap::new();
        vendors.insert("claude".to_owned(), Some(vendor.clone()));
        vendors.insert("other".to_owned(), None);
        let (send, events) = mpsc::unbounded_channel();
        let service = LoginService::new(
            Config::default(),
            vendors,
            Arc::new(Sequence::new("login")),
            Box::new(move |progress| {
                let _ = send.send(progress.clone());
            }),
            Box::new(|_| {}),
        );
        Self { service: Arc::new(service), vendor, events }
    }

    pub(crate) async fn next(&mut self) -> Progress {
        // A paused clock runs to this limit only when nothing else can happen.
        tokio::time::timeout(Duration::from_secs(3600), self.events.recv()).await.unwrap().unwrap()
    }

    pub(crate) async fn reach(&mut self, state: LoginState) -> Progress {
        let next = self.next().await;
        assert_eq!(next.state, state);
        next
    }

    pub(crate) fn no_event(&mut self) {
        assert!(self.events.try_recv().is_err());
    }

    pub(crate) async fn start(&mut self) -> String {
        let id = self.service.start(APP, "claude").await.unwrap();
        assert_eq!(self.reach(LoginState::Started).await.login_id, id);
        id
    }

    pub(crate) fn snapshot(&self) -> String {
        String::from_utf8(self.service.snapshot().unwrap()).unwrap()
    }
}

pub(crate) fn refused<T>(result: Result<T, Error>) -> (Code, String) {
    match result {
        Ok(_) => panic!("the call was accepted"),
        Err(err) => expose(&err),
    }
}
