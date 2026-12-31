//! The team card (FUG-591): a press on a team lead row in the sidebar, or on the member pill in the lead's composer
//! row, grows it into a floating card of the team. Only a press on a member, or on the card's header for the lead,
//! opens a session. The card itself is `card_shell`; `team_card_parts` says what is on it.

use std::rc::Rc;

use fugue_store::{SessionStore, WindowState};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Bounds, Context, Entity, FocusHandle, IntoElement, Pixels, Render, Window};

use ui_kit::{px, Tokens, RADIUS_CONTROL, RADIUS_ROW};

use crate::card_parts::{layout_above, layout_beside_row, Layout};
use crate::card_shell::{pill_focus, CardHost, CardShell, Paint, Pill, Room};
use crate::subagents_header::{pill_content, Activity, Ring};
use crate::team_card_parts::Team;
use crate::tree_row::{row_element, RowLook};

/// The member rows built at first, and how many more each "Show more" adds.
const PAGE: usize = 50;

/// Shows a picked session.
type OnOpen = Rc<dyn Fn(&str, &mut App)>;

/// Where the card grows from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum From {
    /// The member pill in the lead's composer row.
    Pill,
    /// The lead's row in the sidebar.
    Row,
}

/// The team of one lead, in one window.
pub struct TeamCard {
    sessions: Entity<SessionStore>,
    from: From,
    /// The lead's session.
    lead: String,
    on_open: OnOpen,
    pub(crate) shell: CardShell,
    limit: usize,
    /// The sidebar tree's revision last seen.
    seen: u64,
    /// The member rows of the card as last drawn, so that a press knows which session it is on.
    ids: Vec<String>,
    /// Takes the keyboard when the pill goes from under its card.
    fallback: Option<FocusHandle>,
    /// What the composer's row has room for.
    pub(crate) room: Room,
}

impl CardHost for TeamCard {
    fn shell(&self) -> &CardShell {
        &self.shell
    }

    fn shell_mut(&mut self) -> &mut CardShell {
        &mut self.shell
    }
}

impl TeamCard {
    /// The pill in the composer's row of the lead `lead`, and its card. `on_open` shows a picked session; `fallback`, the
    /// composer's field, takes the keyboard if the pill goes while the card has it.
    pub fn pill(
        sessions: Entity<SessionStore>,
        lead: String,
        on_open: impl Fn(&str, &mut App) + 'static,
        fallback: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = pill_focus(cx);
        let card = Self::new(sessions, From::Pill, lead, focus, Rc::new(on_open), window, cx);
        Self { fallback: Some(fallback), ..card }
    }

    /// The sidebar's card. `list` is the tree's focus handle, which takes the keyboard back.
    pub(crate) fn rows(
        sessions: Entity<SessionStore>,
        window_state: Entity<WindowState>,
        list: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let on_open = move |id: &str, cx: &mut App| {
            window_state.update(cx, |window, cx| window.row_opened(id.to_owned(), false, cx));
        };
        Self::new(sessions, From::Row, String::new(), list, Rc::new(on_open), window, cx)
    }

    fn new(
        sessions: Entity<SessionStore>,
        from: From,
        lead: String,
        focus: FocusHandle,
        on_open: OnOpen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_in(&sessions, window, |this, sessions, window, cx| {
            let tree = sessions.read(cx).tree();
            if std::mem::replace(&mut this.seen, tree.rev()) == tree.rev() {
                return;
            }
            // A team the tree no longer holds takes its card down, and so does one with no member left when the card
            // is the pill's: the pill goes with the last member.
            let row = this.from == From::Row;
            let gone = tree.team_of(&this.lead).is_none_or(|team| !row && team.children.is_empty());
            if this.shell.open && gone {
                if row {
                    this.shell.shut();
                    this.shell.focus_anchor_next();
                } else {
                    this.shell.lose_anchor(this.fallback.as_ref(), window, cx);
                }
            }
            cx.notify();
        })
        .detach();
        let vault = sessions.read(cx).vault().clone();
        cx.observe_in(&vault, window, |this, _, window, cx| {
            let store = this.sessions.read(cx);
            if this.shell.open && store.is_live() && store.vault_blocks(cx) {
                // The gate takes the whole window: neither the pill, the row nor the composer is left.
                this.shell.lose_anchor(None, window, cx);
                cx.notify();
            }
        })
        .detach();
        let seen = sessions.read(cx).tree().rev();
        Self {
            sessions,
            from,
            lead,
            on_open,
            shell: CardShell::new(focus, window, cx),
            limit: PAGE,
            seen,
            ids: Vec::new(),
            fallback: None,
            room: Room::default(),
        }
    }

    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.shell.open {
            self.limit = PAGE;
        }
        self.shell.toggle(window, cx);
    }

    /// How many members the lead's pill stands for, which is 0 when there is no pill.
    pub(crate) fn agents(&self, cx: &App) -> usize {
        let tree = self.sessions.read(cx).tree();
        tree.team_of(&self.lead).map_or(0, |lead| lead.children.iter().filter(|node| node.session.is_some()).count())
    }

    pub(crate) fn is_open(&self) -> bool {
        self.shell.open
    }

    /// A press on a lead row, or Enter on it. `at` is the row's place, if it is on screen.
    pub(crate) fn press_row(&mut self, lead: String, at: Option<Bounds<Pixels>>, cx: &mut Context<Self>) {
        // A second press on the row the card stands over takes it down.
        if self.shell.open && self.lead == lead {
            self.shell.close(None, cx);
            return;
        }
        self.lead = lead;
        self.limit = PAGE;
        self.shell.anchor.set(at.unwrap_or_default());
        self.shell.start_over();
        self.shell.open_card(cx);
    }

    /// The lead whose row the open card hangs on, and where the card thinks the row is.
    pub(crate) fn tracked(&self) -> Option<(&str, Bounds<Pixels>)> {
        (self.from == From::Row && self.shell.open).then(|| (self.lead.as_str(), self.shell.anchor.get()))
    }

    /// Where the row is now: a row that has scrolled out of the list takes the card down.
    pub(crate) fn place(&mut self, at: Option<Bounds<Pixels>>, cx: &mut Context<Self>) {
        match at {
            Some(at) => self.shell.anchor.set(at),
            None => {
                self.shell.shut();
                self.shell.focus_anchor_next();
            }
        }
        cx.notify();
    }

    /// Takes the card down, for a sidebar that is being hidden.
    pub(crate) fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.shell.shut();
        cx.notify();
    }

    /// Shows a session and closes the card. A card on its way out takes no press.
    fn pick(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.shell.open {
            return;
        }
        self.shell.close(None, cx);
        if self.from == From::Row {
            self.shell.focus_anchor_next();
        }
        (self.on_open)(id, cx);
    }

    /// The card's header: the lead's session.
    pub(crate) fn open_lead(&mut self, cx: &mut Context<Self>) {
        self.pick(&self.lead.clone(), cx);
    }

    /// A member's session, or the next page of members.
    pub(crate) fn open_row(&mut self, ix: usize, _apart: bool, cx: &mut Context<Self>) {
        match self.ids.get(ix).cloned() {
            Some(id) => self.pick(&id, cx),
            None => {
                self.limit += PAGE;
                cx.notify();
            }
        }
    }

    /// The lead's row as the sidebar draws it, which fades while the card grows over it.
    fn row_behind(&self, cx: &App) -> Option<AnyElement> {
        let rows = self.sessions.read(cx).tree().rows();
        let row = rows.iter().find(|row| row.session_id() == Some(&self.lead))?;
        let look = RowLook { selected: false, cursor: false, press: None };
        Some(row_element(row, look, Box::new(|_, _, _| {}), Box::new(|_, _, _| {}), Box::new(|_, _, _| {}), None, cx))
    }
}

impl Render for TeamCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let u = self.shell.progress(window, cx);
        let row = self.from == From::Row;
        // The sidebar's card draws nothing of its own while it is away.
        if row && u <= 0.0 {
            self.shell.sync(None, window, cx);
            return div();
        }
        let limit = if u > 0.0 { self.limit } else { 0 };
        let Some(mut team) = self.sessions.read(cx).tree().team_of(&self.lead).and_then(|lead| Team::read(lead, limit)) else {
            self.shell.open = false;
            return div();
        };
        self.ids = (0..team.row_count()).map_while(|ix| team.member_id(ix)).collect();
        self.shell.sync((u > 0.0).then(|| team.row_count()), window, cx);
        // The pill and the card share one list, so that each avatar flies from where it stands.
        if !row {
            team.faces.truncate(1 + self.room.runs);
        }
        let more = self.agents(cx).saturating_sub(team.faces.len() - 1);
        let anchor = self.shell.anchor.get();
        let viewport = window.viewport_size();
        let layout: Layout = if row {
            layout_beside_row(team.row_count(), anchor, viewport)
        } else {
            layout_above(team.row_count(), false, anchor, viewport)
        };
        let pill = (!row).then(|| {
            self.shell.pill(
                Pill {
                    id: "composer-team-button",
                    label: team.label.clone(),
                    tooltip: team.tooltip.clone(),
                    faces: &team.faces,
                    more,
                    busy: team.working > 0,
                    mark: self.room.mark,
                    shown: u <= 0.0 || !layout.covers(anchor),
                    toggle: Self::toggle,
                },
                cx,
            )
        });
        // A row not yet drawn has no place to grow from: the next frame has it.
        let overlay = (u > 0.0 && anchor.size.height > px(0.0)).then(|| {
            let flying = if row { 0 } else { team.faces.len() };
            let content = self.body(&team, u, layout, flying, PAGE, cx);
            let left = if row {
                self.row_behind(cx)
            } else {
                let activity = Activity::at_rest(team.working > 0 && self.room.mark);
                let ring = Ring::flat(Tokens::of(cx).panel_fill);
                Some(pill_content(&team.faces, more, false, activity, &ring, cx).into_any_element())
            };
            let paint = Paint {
                u,
                layout,
                radius: if row { RADIUS_ROW } else { RADIUS_CONTROL },
                left_behind: left,
                faces: &team.faces[..flying],
                content,
            };
            self.shell.overlay(paint, window, cx)
        });
        div().flex().children(pill).children(overlay)
    }
}
