//! The composer (FUG-413, FUG-414, FUG-578, FUG-606): a Kit multi-line input whose Enter does what the host says (send,
//! steer while the turn works, queue for the end of the turn, start a session from a draft) and one button for the same
//! in a borderless one-row box, a quiet row under it whose chips open panels, and the lines above. Shift+Enter adds a
//! line.
//!
//! The text is emptied only when the host accepted the prompt (`ComposerEvent::Clear`); while a call is in flight
//! the buttons are disabled and a failure shows the host's reason above the input with the text kept. The Kit
//! input registers itself as the window's platform input handler, which is what lets the desktop's input method
//! (IBus, Fcitx5) compose into it; see the IME notes in the README.

use gpui::prelude::*;
use gpui::{canvas, div, App, Context, Entity, FocusHandle, Focusable as _, IntoElement, Render, Subscription, Task, Window};
use gpui_component::input::{InputEvent, TextareaState};
use gpui_component::v_flex;

use fugue_store::{AccountsStore, ComposerAction, ComposerEvent, ComposerLibrary, ComposerStore, ComposerTarget, Transcript};
use ui_kit::{
    px, textarea, ControlSize, Retained, Tokens, COMPOSER_BELOW_H, COMPOSER_DOCK_PAD, COMPOSER_MAX_W, COMPOSER_PAD, GUTTER, RADIUS_COMPOSER,
};

use crate::composer_arrival::Gliding;
use crate::composer_command::CaretMenu;
use crate::composer_draft::Heading;
use crate::composer_files::{route, FileViews, Route};
use crate::composer_input::InputKeys;
use crate::composer_library_view::LibraryUi;
use crate::composer_panels::{Kind, Panels};
use crate::composer_pills::Pills;
use crate::composer_row::RowMotion;
use crate::composer_status::StatusUi;
use crate::composer_tray::{TrayKey, TrayRow};
use crate::stopped_banner::BannerMotion;

pub(crate) const PLACEHOLDER: &str = "Message Fugue, / for commands";
pub(crate) const MAX_ROWS: usize = 8;

pub struct Composer {
    pub(crate) input: Entity<TextareaState>,
    pub(crate) store: Entity<ComposerStore>,
    /// The demo has no host: Send adds a local message to the synthetic transcript. `None` for the new-session draft,
    /// which belongs to no transcript.
    pub(crate) transcript: Option<Entity<Transcript>>,
    /// The key of the target the input holds the text of.
    pub(crate) shown: Option<String>,
    pub(crate) panels: Panels,
    /// The `/` and `@` menus (FUG-579).
    pub(crate) menu: CaretMenu,
    pub(crate) held: Retained<TrayKey, TrayRow>,
    /// The stopped banner and its failure line as drawn, the departing ones included (`stopped_banner.rs`).
    pub(crate) banner: BannerMotion,
    pub(crate) motion: RowMotion,
    pub(crate) files: FileViews,
    /// The field's history, Escape and height, and the prompt library (FUG-581).
    pub(crate) keys: InputKeys,
    pub(crate) library: LibraryUi,
    /// The sign-in to an MCP server, from the row under the box (FUG-581).
    pub(crate) status: StatusUi,
    /// The subagent and team pills of the row under the box. A new session has none.
    pub(crate) pills: Option<Pills>,
    /// The accounts, whose quota windows the row under the box shows (`composer_limits.rs`).
    pub(crate) accounts: Option<Entity<AccountsStore>>,
    /// The wait for the first of those windows to start again, by when that is.
    pub(crate) limits_wait: Option<(i64, Task<()>)>,
    /// The way down from the middle of a new session, while it lasts.
    pub(crate) gliding: Option<Gliding>,
    pub(crate) listening: Vec<Subscription>,
    /// The slot is closing: the lines and chips stay as last drawn (`retire`).
    pub(crate) retired: bool,
    /// A new session's title, while this composer stands in the middle of the slot.
    pub(crate) heading: Option<Heading>,
}

impl Composer {
    /// The text field's focus handle, for a caller that moves the window's focus into the session.
    pub fn input_focus(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }

    /// The choice a new session starts with to be like the open one (the stopped banner's New session).
    pub fn new_session_choice(&self, cx: &App) -> Option<fugue_store::DraftChoice> {
        self.store.read(cx).state().same_again()
    }

    /// True while the input method holds an uncommitted composition in the field.
    pub fn is_composing(&self, cx: &App) -> bool {
        self.input.read(cx).is_composing() || self.library.is_composing(cx) || self.status.is_composing(cx) || self.panels.is_composing(cx)
    }

    /// The text the input holds now, for the app to keep when this composer's session is no longer shown.
    pub fn text(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    /// The view of a session whose slot is closing: it is drawn until the slot has folded away, so it stops listening
    /// to its store here, when it would have been dropped, and closes what stands over it. The store lets go of the
    /// session's files and failure at once; the view goes on showing the lines and chips it last drew.
    pub fn retire(&mut self, cx: &mut Context<Self>) {
        self.retired = true;
        self.listening.clear();
        self.panels.reset(cx);
        self.menu = CaretMenu::default();
    }

    /// The keyboard shortcut: the agent panel opens, or what is open closes.
    pub fn toggle_agent_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_panel(Kind::Agent, window, cx);
    }

    /// The bottom edge of the composer as last drawn, in the window: where one that leaves the middle of a new session
    /// starts from.
    pub fn departure(&self) -> Option<gpui::Pixels> {
        let bounds = self.panels.composer.get();
        (bounds.size.height > px(0.0)).then(|| bounds.bottom() + px(COMPOSER_BELOW_H))
    }

    pub fn new(store: Entity<ComposerStore>, transcript: Option<Entity<Transcript>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, MAX_ROWS).submit_on_enter(true).placeholder(PLACEHOLDER));
        let on_input = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            match event {
                InputEvent::PressEnter { secondary: false, shift: false } => this.send(window, cx),
                // Send is off while the text is blank: it is drawn again as the text changes. The text is also
                // reported, so another window's view of the same composer shows it.
                InputEvent::Change => {
                    this.report_typed(cx);
                    cx.notify();
                }
                InputEvent::Focus => {
                    this.sync_menu(window, cx);
                    // The command list may have moved while the field was away, and that signal was not taken.
                    this.menu_stale(window, cx);
                }
                InputEvent::Blur => {
                    // The key's release goes elsewhere now.
                    this.release_escape();
                    cx.notify();
                }
                _ => {}
            }
        });
        // The caret moves without a change of text: the menus follow every notice of the input.
        let on_caret = cx.observe_in(&input, window, |this, _, window, cx| this.sync_menu(window, cx));
        let on_store = cx.subscribe_in(&store, window, |this, _, event: &ComposerEvent, window, cx| {
            match event {
                ComposerEvent::Menu { ticket, answer } => this.menu_answered(*ticket, answer.clone(), cx),
                ComposerEvent::CommandsStale => this.menu_stale(window, cx),
                _ => {}
            }
            if let ComposerEvent::Restore { key, text } = event {
                // Text handed on after this input was built: it goes below what the user typed since.
                if this.shown.as_deref() == Some(key.as_str()) {
                    let typed = this.input.read(cx).value().to_string();
                    let joined = if typed.trim().is_empty() { text.clone() } else { format!("{typed}\n{text}") };
                    this.input.update(cx, |input, cx| input.set_value(joined, window, cx));
                    this.report_typed(cx);
                }
            }
            if let ComposerEvent::Typed { key, text } = event {
                // Another view of this composer was typed in: this one shows the same text.
                if this.shown.as_deref() == Some(key.as_str()) && this.input.read(cx).value().as_str() != text.as_str() {
                    this.input.update(cx, |input, cx| input.set_value(text.clone(), window, cx));
                }
            }
            if let ComposerEvent::Clear { key, text } = event {
                // The host accepted: only now is the text let go, and only if the input shows that target and still
                // holds what was sent (text typed since stays).
                let same = this.input.read(cx).value().trim_end() == text.as_str();
                if this.shown.as_deref() == Some(key.as_str()) && same {
                    this.input.update(cx, |input, cx| input.set_value("", window, cx));
                    this.keys.expanded = false;
                    // What was sent is not typed any more: the same words typed again are a new draft.
                    this.report_typed(cx);
                }
            }
        });
        let on_change = cx.observe_in(&store, window, |this, _, window, cx| {
            this.follow_banner(cx);
            this.sync(window, cx);
            this.panels.agent_view = None;
            // What the target lets the menus ask about may have just arrived.
            this.sync_menu(window, cx);
            cx.notify();
        });
        let library_shared = ComposerLibrary::global(cx);
        let on_late = cx.observe_in(&library_shared, window, |this, _, window, cx| this.take_late_paths(window, cx));
        let (panels, on_panels) = Panels::new(window, cx);
        let (library, on_library) = LibraryUi::new(window, cx);
        let mut subscriptions = vec![on_input, on_caret, on_store, on_change, on_late];
        subscriptions.extend(on_panels);
        subscriptions.extend(on_library);
        let mut this = Self {
            input,
            store,
            transcript,
            shown: None,
            panels,
            menu: CaretMenu::default(),
            held: Retained::default(),
            banner: BannerMotion::default(),
            motion: RowMotion::default(),
            files: FileViews::default(),
            keys: InputKeys::default(),
            library,
            status: StatusUi::default(),
            pills: None,
            accounts: None,
            limits_wait: None,
            gliding: None,
            heading: None,
            listening: subscriptions,
            retired: false,
        };
        this.sync(window, cx);
        this
    }

    /// Moves the input to the target the app wants: the text typed for the one left is kept, the text kept for the new one comes back.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A locked vault ends the sign-in while this view is not drawn: the typed address does not wait for a render.
        if self.store.read(cx).controls().sign_in().is_none() {
            self.status.callback = None;
        }
        if !self.store.read(cx).wants_other() {
            // A view built for a composer that another window's view already moved to its target: it starts with the text
            // that window's view reported.
            if self.shown.is_none() {
                self.shown = self.store.read(cx).state().key();
                let typed = self.shown.as_deref().and_then(|key| self.store.read(cx).typed_text(key)).map(str::to_owned);
                if let Some(text) = typed.filter(|text| !text.is_empty()) {
                    self.input.update(cx, |input, cx| input.set_value(text, window, cx));
                }
                self.take_late_paths(window, cx);
            }
            return;
        }
        let text = self.input.read(cx).value().to_string();
        let shown = self.shown.clone();
        let restored = self.store.update(cx, |store, cx| store.sync(shown.as_deref(), &text, cx));
        self.shown = self.store.read(cx).state().key();
        // What was open or folding belongs to the target left.
        self.panels.reset(cx);
        self.menu = CaretMenu::default();
        self.held.clear();
        self.motion = RowMotion::default();
        self.files.reset();
        self.library.forget();
        self.status = StatusUi::default();
        // The expanded field and a walk of the history belong to the target left.
        self.keys.history = Default::default();
        self.keys.expanded = false;
        if let Some(text) = restored {
            self.input.update(cx, |input, cx| input.set_value(text, window, cx));
            // Another window's view of this composer starts from what this one shows.
            self.report_typed(cx);
        }
        self.take_late_paths(window, cx);
    }

    /// Tells the store what the input holds for the target it shows.
    pub(crate) fn report_typed(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.shown.clone() else { return };
        let text = self.input.read(cx).value().to_string();
        self.store.update(cx, |store, cx| store.typed(&key, &text, cx));
    }

    pub(crate) fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().to_string();
        let store = self.store.read(cx);
        let said = text.trim().to_owned();
        let demo_send = !store.is_live() && store.state().action() == Some(ComposerAction::Send) && self.transcript.is_some();
        let held = !store.state().attached().is_empty() || !store.state().pastes().is_empty();
        let route = route(demo_send, !said.is_empty(), held);
        let echo = self.transcript.clone().filter(|_| route != Route::Store);
        if let (Route::Echo, Some(transcript)) = (&route, &echo) {
            transcript.update(cx, |transcript, cx| transcript.send(said, cx));
            self.input.update(cx, |input, cx| input.set_value("", window, cx));
            self.report_typed(cx);
            return;
        }
        // Not cleared here: the input is emptied by `ComposerEvent::Clear` once the host accepts.
        // What left says whether it steers: the repeat of a lost call may be another write than the button shows.
        let sent = self.store.update(cx, |store, cx| store.submit(&text, cx));
        if let (Some(transcript), Some(steers)) = (self.transcript.as_ref(), sent) {
            transcript.update(cx, |transcript, _| transcript.expect_steered(steers));
        }
        if let Some(transcript) = echo.filter(|_| sent.is_some()) {
            transcript.update(cx, |transcript, cx| transcript.send(said, cx));
        }
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.grow_field(window, cx);
        let tray = self.tray(window, cx);
        let width = self.panels.composer.get().size.width;
        let below = self.below_row(width, window, cx);
        let paste = cx.entity().downgrade();
        let field = textarea(&self.input, ControlSize::Default)
            .appearance(false)
            .bordered(false)
            .on_paste(move |item, window, cx| {
                paste.update(cx, |this, cx| this.paste_files(item, window, cx) || this.paste_text(item, cx)).unwrap_or(false)
            })
            .into_any_element();
        let drafting = matches!(self.store.read(cx).state().target(), ComposerTarget::Draft(_));
        let (content, height) = self.box_content(field, drafting, window, cx);
        let overlays = self.overlays(window, cx);
        let menu = self.command_overlay(window, cx);
        let anchor = self.menu_anchor(cx);
        let files = self.file_strip(window, cx);
        let fill = Tokens::of(cx).composer_fill;
        let (bounds, id) = (self.panels.composer.clone(), cx.entity_id());
        let measure = canvas(
            move |drawn, window, cx| {
                // The panels and the narrow chips were laid out from last frame's box.
                if bounds.replace(drawn) != drawn {
                    window.defer(cx, move |_, cx| cx.notify(id));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let keys = self.menu_keys(v_flex(), cx);
        let card = self
            .input_keys(keys, cx)
            .relative()
            .w_full()
            .p(px(COMPOSER_PAD))
            .rounded(px(RADIUS_COMPOSER))
            // No edge and no shadow: the fill alone sets the box off the canvas.
            .bg(fill)
            .children(files)
            .child(content)
            .child(measure)
            .child(anchor);
        let root = v_flex().w_full().children(tray).child(card).child(below).children(overlays).children(menu);
        if drafting {
            return self.drafted(root, height, cx).into_any_element();
        }
        self.arriving(root, window, cx)
    }
}

/// The composer under the transcript, in the flow of the slot: it takes the height it needs (more lines, a reason, a held
/// prompt) and the transcript above gives that height up, so nothing of the transcript lies under it (FUG-420).
pub fn docked(composer: &Entity<Composer>) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .px(px(GUTTER))
        .pb(px(COMPOSER_DOCK_PAD))
        .flex()
        .justify_center()
        .child(div().w_full().max_w(px(COMPOSER_MAX_W)).child(composer.clone()))
}
