//! When the app starts the host again, with a computer that is scripted and a clock that the test moves.

use std::cell::{Cell, RefCell};
use std::sync::mpsc::{channel, Sender};

use fugue_native::{Refusal, Started};
use gpui::{AppContext as _, TestAppContext};

use super::*;

#[derive(Default)]
struct World {
    died: Cell<bool>,
    starts: Cell<usize>,
    answer: RefCell<Option<Sender<Outcome>>>,
}

struct Scene {
    world: Rc<World>,
    store: Entity<SessionStore>,
    starter: Entity<HostStart>,
}

impl Scene {
    fn new(cx: &mut TestAppContext) -> Self {
        let world = Rc::new(World::default());
        let (starts, died) = (world.clone(), world.clone());
        let computer = Computer {
            start: Rc::new(move || {
                let (answer, outcome) = channel();
                starts.starts.set(starts.starts.get() + 1);
                *starts.answer.borrow_mut() = Some(answer);
                Ok(outcome)
            }),
            host_died: Rc::new(move || died.died.get()),
        };
        let store = cx.new(SessionStore::unconnected);
        let starter = cx.new(|cx| HostStart::on(computer, store.clone(), cx));
        Self { world, store, starter }
    }

    /// The first start answers that a host runs.
    fn ready(cx: &mut TestAppContext) -> Self {
        let scene = Self::new(cx);
        scene.starter.update(cx, |starter, cx| starter.begin_start(cx));
        scene.answer(Ok(Started { spawned: true }), cx);
        scene.link(connected(), cx);
        scene
    }

    fn answer(&self, outcome: Outcome, cx: &mut TestAppContext) {
        let answer = self.world.answer.borrow_mut().take().unwrap_or_else(|| panic!("a start is waiting"));
        answer.send(outcome).ok();
        self.wait(1, cx);
    }

    fn link(&self, link: LinkState, cx: &mut TestAppContext) {
        self.store.update(cx, |store, cx| store.report_link(link, cx));
        cx.run_until_parked();
    }

    fn wait(&self, seconds: u64, cx: &mut TestAppContext) {
        cx.executor().advance_clock(Duration::from_secs(seconds));
        cx.run_until_parked();
    }

    /// The host dies and the longest wait passes; the starts it took are answered and the link comes back.
    fn dies(&self, cx: &mut TestAppContext) -> usize {
        let before = self.world.starts.get();
        self.world.died.set(true);
        self.link(LinkState::NotRunning, cx);
        self.wait(10, cx);
        let started = self.world.starts.get() - before;
        if started > 0 {
            self.answer(Ok(Started { spawned: true }), cx);
        }
        self.link(connected(), cx);
        started
    }

    fn state(&self, cx: &mut TestAppContext) -> StartState {
        self.starter.update(cx, |starter, _| starter.state())
    }
}

fn connected() -> LinkState {
    LinkState::Connected { host_version: "test".into() }
}

#[gpui::test]
fn a_host_that_died_is_started_again_and_one_that_was_stopped_is_left(cx: &mut TestAppContext) {
    let scene = Scene::ready(cx);
    // As many stops as there are restarts: none of them may take one.
    for _ in 0..4 {
        scene.world.died.set(false);
        scene.link(LinkState::NotRunning, cx);
        scene.wait(10, cx);
        assert_eq!(scene.world.starts.get(), 1, "a stopped host is not started again");
        scene.link(connected(), cx);
    }
    assert_eq!(scene.dies(cx), 1);
}

/// The Rust host copies the database before its first start on it, for minutes, and writes no `host.json` of its
/// own until it serves: one that an earlier host left behind must not read as this one having died.
#[gpui::test]
fn no_restart_while_a_start_is_under_way(cx: &mut TestAppContext) {
    let scene = Scene::new(cx);
    scene.world.died.set(true);
    scene.starter.update(cx, |starter, cx| starter.begin_start(cx));
    scene.link(LinkState::NotRunning, cx);
    scene.wait(600, cx);
    assert_eq!(scene.world.starts.get(), 1);
}

#[gpui::test]
fn a_host_that_refused_the_data_directory_is_not_started_again(cx: &mut TestAppContext) {
    for refusal in [Refusal::DataDirInUse, Refusal::StoreUnsupported] {
        // The first start, and a restart after a death.
        for died_first in [false, true] {
            let scene = if died_first { Scene::ready(cx) } else { Scene::new(cx) };
            scene.world.died.set(true);
            if died_first {
                scene.link(LinkState::NotRunning, cx);
                scene.wait(10, cx);
            } else {
                scene.starter.update(cx, |starter, cx| starter.begin_start(cx));
            }
            let started = scene.world.starts.get();
            scene.answer(Err(StartError::Refused(refusal)), cx);
            scene.link(LinkState::Connecting, cx);
            scene.link(LinkState::NotRunning, cx);
            scene.wait(60, cx);
            assert_eq!(scene.world.starts.get(), started, "{refusal:?}, after a death: {died_first}");
            assert_eq!(scene.state(cx), StartState::Failed(StartError::Refused(refusal)));
        }
    }
}

#[gpui::test]
fn a_restart_that_waits_is_shown_as_a_start(cx: &mut TestAppContext) {
    let scene = Scene::ready(cx);
    scene.world.died.set(true);
    scene.link(LinkState::NotRunning, cx);
    assert_eq!(scene.state(cx), StartState::Starting);
    // Stopped on purpose while the restart waited: no start follows, and none is shown.
    scene.world.died.set(false);
    scene.wait(10, cx);
    assert_eq!(scene.state(cx), StartState::Ready);
}

#[gpui::test]
fn the_wait_is_followed_by_a_second_look_at_the_host(cx: &mut TestAppContext) {
    let scene = Scene::ready(cx);
    scene.world.died.set(true);
    scene.link(LinkState::NotRunning, cx);
    // Stopped on purpose while the restart waited.
    scene.world.died.set(false);
    scene.wait(10, cx);
    assert_eq!(scene.world.starts.get(), 1);
}

#[gpui::test]
fn the_users_retry_gives_the_restarts_back(cx: &mut TestAppContext) {
    let scene = Scene::ready(cx);
    let started: Vec<usize> = (0..5).map(|_| scene.dies(cx)).collect();
    assert_eq!(started, [1, 1, 1, 1, 0], "a host that dies at once every time is left after four");
    scene.starter.update(cx, |starter, cx| starter.retry(cx));
    scene.wait(1, cx);
    assert_eq!(scene.dies(cx), 1);
}

#[gpui::test]
fn a_host_that_answers_after_a_failed_start_is_ready_and_a_later_death_is_restarted(cx: &mut TestAppContext) {
    let scene = Scene::new(cx);
    scene.starter.update(cx, |starter, cx| starter.begin_start(cx));
    scene.answer(Err(StartError::Spawn("late".into())), cx);
    assert!(matches!(scene.state(cx), StartState::Failed(_)));
    scene.link(connected(), cx);
    assert_eq!(scene.state(cx), StartState::Ready);
    assert_eq!(scene.dies(cx), 1);
}

#[gpui::test]
fn a_start_that_fails_under_a_link_that_is_up_shows_no_failure(cx: &mut TestAppContext) {
    let scene = Scene::new(cx);
    scene.starter.update(cx, |starter, cx| starter.begin_start(cx));
    scene.link(connected(), cx);
    scene.answer(Err(StartError::Spawn("late".into())), cx);
    assert_eq!(scene.state(cx), StartState::Ready);
}
