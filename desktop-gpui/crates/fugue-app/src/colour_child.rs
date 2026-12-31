//! The files of the Code slot are read and coloured by a child of this program (FUG-714): `fugue-native` runs it,
//! `ui-kit` says what is asked and takes the answer, and this joins the two. The vault's lock ends it.

use std::sync::Arc;

use fugue_native::{ColourAnswer, ColourStop as Stopped, Colourer};
use fugue_store::{SessionStore, VaultPhase};
use gpui::{App, Entity};
use ui_kit::{ColourJob, ColourProcess, ColourStop};

struct Child(Colourer);

impl ColourProcess for Child {
    fn ask(&self, job: ColourJob) {
        self.0.ask(Box::new(move || {
            let (request, answer, dropped) = job()?;
            let take: ColourAnswer = Box::new(move |result| {
                answer(result.map_err(|stop| match stop {
                    Stopped::TooSlow => ColourStop::TooSlow,
                    Stopped::TooMuchMemory => ColourStop::TooMuchMemory,
                    Stopped::Failed => ColourStop::Failed,
                }))
            });
            Some((request, take, dropped))
        }));
    }

    fn stop(&self) {
        self.0.stop();
    }
}

/// At the start of the app, while its file is the one that runs.
pub fn install() {
    match Colourer::own_program() {
        Ok(colourer) => ui_kit::install_colour_process(Arc::new(Child(colourer))),
        Err(err) => eprintln!("files are shown without colours: {err}"),
    }
}

/// No text waits for its colours, and no process holds one, once the vault locks.
pub fn follow_vault(store: &Entity<SessionStore>, cx: &mut App) {
    let vault = store.read(cx).vault().clone();
    let mut locked = false;
    cx.observe(&vault, move |vault, cx| {
        let now = vault.read(cx).state().phase == VaultPhase::Locked;
        if now && !locked {
            ui_kit::stop_colouring();
        }
        locked = now;
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use gpui::{AppContext as _, TestAppContext};

    use super::*;

    static STOPS: AtomicUsize = AtomicUsize::new(0);

    struct Counted;

    impl ColourProcess for Counted {
        fn ask(&self, _: ColourJob) {}

        fn stop(&self) {
            STOPS.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[gpui::test]
    fn each_lock_of_the_vault_ends_the_reading_of_files_once(cx: &mut TestAppContext) {
        ui_kit::install_colour_process(Arc::new(Counted));
        let store = cx.new(SessionStore::unconnected);
        cx.update(|cx| follow_vault(&store, cx));
        for (state, stops) in [("unlocked", 0), ("locked", 1), ("locked", 1), ("unlocked", 1), ("locked", 2)] {
            store.update(cx, |store, cx| store.report_vault(state, cx));
            cx.run_until_parked();
            assert_eq!(STOPS.load(Ordering::SeqCst), stops, "{state}");
        }
    }
}
