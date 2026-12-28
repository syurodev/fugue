//! The subagent pill and the team pill in the composer's quiet row (FUG-608), and what gives way when a narrow slot has
//! no room for all of the row. The pills are their own views (`subagent_card`, `team_card`); this places them and tells
//! them how many avatars to show.

use gpui::prelude::*;
use gpui::{Context, Entity, Subscription};

use crate::card_shell::Room;
use crate::composer::Composer;
use crate::subagent_card::SubagentCard;
use crate::subagents_header::{pill_width, PILL_RUNS};
use crate::team_card::TeamCard;

/// The space between two chips of the row.
pub(crate) const ROW_GAP: f32 = 2.0;
/// What the model chip keeps whatever else gives way: enough to read the start of a name.
const MODEL_MIN: f32 = 40.0;

/// The pills of one session's composer.
pub(crate) struct Pills {
    subagents: Entity<SubagentCard>,
    team: Entity<TeamCard>,
    _redraw: [Subscription; 2],
}

/// The other chips of the row, each by about its width, or `None` when it is not there.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Chips {
    /// A new session's workspace. It can shrink, so it is only the limits that make way for it.
    pub(crate) workspace: Option<f32>,
    pub(crate) mode: Option<f32>,
    pub(crate) mcp: Option<f32>,
    pub(crate) quota: Option<f32>,
    pub(crate) context: Option<f32>,
    /// The quota windows, as many as fit (`composer_limits.rs`).
    pub(crate) limits: Option<f32>,
    /// What the model chip takes to be read whole. Run avatars give way for it; nothing else does.
    pub(crate) model: f32,
}

/// What must stay whatever the room: the chip or pill whose panel or card is open.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Held {
    pub(crate) team: bool,
    pub(crate) mcp: bool,
    pub(crate) mode: bool,
}

/// What the row holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Fit {
    pub(crate) runs: usize,
    pub(crate) mark: bool,
    pub(crate) team: bool,
    pub(crate) mcp: bool,
    pub(crate) mode: bool,
}

impl Fit {
    const ALL: Self = Self { runs: PILL_RUNS, mark: true, team: true, mcp: true, mode: true };

    fn width(self, chips: Chips, model: f32, subagents: usize, team: usize) -> f32 {
        let pill = |agents: usize| (agents > 0).then(|| pill_width(agents, self.runs, self.mark));
        let items = [
            chips.workspace,
            chips.mode.filter(|_| self.mode),
            chips.mcp.filter(|_| self.mcp),
            pill(subagents),
            pill(if self.team { team } else { 0 }),
            chips.quota,
            Some(model),
            chips.context,
            chips.limits,
        ];
        // The spacer is an item too, so there is a gap for each of the others.
        items.into_iter().flatten().map(|width| width + ROW_GAP).sum()
    }
}

/// What fits in `avail`, giving way in this order: run avatars, down to one, as long as the model's name is cut; then,
/// only when the model chip would be left with next to nothing, the team pill when both pills are there
/// (the lead's row in the sidebar opens the same card); the MCP chip; the permission mode; the marks of activity (the
/// avatars keep their status dots). The model and the context ring always stay, and so does an avatar on each pill.
pub(crate) fn fit(avail: f32, chips: Chips, subagents: usize, team: usize, held: Held) -> Fit {
    let mut fit = Fit::ALL;
    if subagents == 0 && team == 0 {
        return fit;
    }
    let steps: [fn(&mut Fit, usize, Held); 6] = [
        |fit, _, _| fit.runs = 2,
        |fit, _, _| fit.runs = 1,
        |fit, subagents, held| fit.team = subagents == 0 || held.team,
        |fit, _, held| fit.mcp = held.mcp,
        |fit, _, held| fit.mode = held.mode,
        |fit, _, _| fit.mark = false,
    ];
    for (ix, step) in steps.into_iter().enumerate() {
        // The first two steps are the avatars'.
        let model = if ix < 2 { chips.model.max(MODEL_MIN) } else { MODEL_MIN };
        if fit.width(chips, model, subagents, team) <= avail {
            break;
        }
        step(&mut fit, subagents, held);
    }
    fit
}

/// How many of the quota windows named in short the row has room for. They give way before anything else does: `named` is
/// the width with all of them, `one` with the fullest alone.
pub(crate) fn limits_room(avail: f32, chips: Chips, (named, one): (f32, f32), subagents: usize, team: usize) -> LimitsRoom {
    let fits = |limits: f32, fit: Fit| fit.width(Chips { limits: Some(limits), ..chips }, chips.model, subagents, team) <= avail;
    let least = Fit { runs: 1, ..Fit::ALL };
    if fits(named, Fit::ALL) {
        LimitsRoom::Named
    } else if fits(one, least) {
        LimitsRoom::Fullest
    } else {
        LimitsRoom::None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LimitsRoom {
    Named,
    Fullest,
    None,
}

impl Composer {
    /// How many agents the pills stand for: subagents, then the team.
    pub(crate) fn pill_agents(&self, cx: &gpui::App) -> (usize, usize) {
        self.pills.as_ref().map_or((0, 0), |p| (p.subagents.read(cx).agents(cx), p.team.read(cx).agents(cx)))
    }

    /// Gives this composer the pills of its session. Each draws itself again when its runs or members change, and so
    /// does the row, which may have had no place for it yet.
    pub fn set_pills(&mut self, subagents: Entity<SubagentCard>, team: Entity<TeamCard>, cx: &mut Context<Self>) {
        let redraw = [cx.observe(&subagents, |_, _, cx| cx.notify()), cx.observe(&team, |_, _, cx| cx.notify())];
        self.pills = Some(Pills { subagents, team, _redraw: redraw });
        cx.notify();
    }

    /// Fits the pills into a row with `avail` for its chips (`None` before the first layout) and returns what the row
    /// holds with them, subagents first. A session with no runs and no team has no pill and takes no room.
    pub(crate) fn place_pills(
        &self,
        avail: Option<f32>,
        chips: Chips,
        mut held: Held,
        cx: &mut Context<Self>,
    ) -> (Fit, Vec<gpui::AnyElement>) {
        let Some(pills) = &self.pills else { return (Fit::ALL, Vec::new()) };
        let (subagents, team) = self.pill_agents(cx);
        held.team = pills.team.read(cx).is_open();
        let fit = avail.map_or(Fit::ALL, |avail| fit(avail, chips, subagents, team, held));
        let room = Room { runs: fit.runs, mark: fit.mark };
        let mut out = Vec::new();
        if subagents > 0 {
            pills.subagents.update(cx, |card, _| card.room = room);
            out.push(pills.subagents.clone().into_any_element());
        }
        if team > 0 && fit.team {
            pills.team.update(cx, |card, _| card.room = room);
            out.push(pills.team.clone().into_any_element());
        }
        (fit, out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHIPS: Chips =
        Chips { workspace: None, mode: Some(28.0), mcp: Some(44.0), quota: None, context: Some(28.0), limits: None, model: 120.0 };

    fn fitted(avail: f32, subagents: usize, team: usize) -> Fit {
        fit(avail, CHIPS, subagents, team, Held::default())
    }

    #[test]
    fn a_wide_row_holds_everything() {
        assert_eq!(fitted(640.0, 7, 8), Fit::ALL);
        assert_eq!(fitted(100.0, 0, 0), Fit::ALL);
    }

    #[test]
    fn avatars_give_way_first_and_one_always_stays() {
        // Room for everything but a model name read whole: only the avatars give way.
        let narrow = fitted(426.0, 7, 8);
        assert!(narrow.runs < PILL_RUNS && narrow.team && narrow.mcp && narrow.mode, "{narrow:?}");
        assert_eq!(fitted(0.0, 7, 8).runs, 1);
    }

    #[test]
    fn the_limits_shrink_to_one_window_and_then_go() {
        let room = |avail| limits_room(avail, CHIPS, (110.0, 56.0), 2, 0);
        assert_eq!(room(900.0), LimitsRoom::Named);
        assert_eq!(room(0.0), LimitsRoom::None);
        let shrunk = (0..900).map(|w| room(w as f32)).filter(|r| *r == LimitsRoom::Fullest).count();
        assert!(shrunk >= 50, "one window has its own range: {shrunk}");
    }

    /// Wherever one window is let in, the avatars are the only thing that gives way for it.
    #[test]
    fn the_limits_take_no_other_chips_place() {
        for (subagents, team) in [(7, 0), (7, 8), (0, 0)] {
            for avail in 0..900 {
                let avail = avail as f32;
                if limits_room(avail, CHIPS, (56.0, 56.0), subagents, team) == LimitsRoom::None {
                    continue;
                }
                let with = fit(avail, Chips { limits: Some(56.0), ..CHIPS }, subagents, team, Held::default());
                assert!(with.team && with.mcp && with.mode && with.mark, "{avail}: {with:?}");
            }
        }
    }

    #[test]
    fn the_limits_make_way_for_a_new_sessions_workspace() {
        let draft = Chips { workspace: Some(200.0), ..CHIPS };
        assert_eq!(limits_room(404.0, CHIPS, (110.0, 56.0), 0, 0), LimitsRoom::Named);
        assert_eq!(limits_room(404.0, draft, (110.0, 56.0), 0, 0), LimitsRoom::None);
    }

    /// The row of a slot 200 wide: 200 less the gutters and the row's own padding.
    #[test]
    fn a_200_px_slot_fits_the_row_with_one_pill() {
        let avail = 144.0;
        for (subagents, team) in [(7, 0), (0, 8), (7, 8)] {
            let fit = fitted(avail, subagents, team);
            assert_eq!(fit, Fit { runs: 1, mark: false, team: subagents == 0, mcp: false, mode: false });
            let width = fit.width(CHIPS, MODEL_MIN, subagents, team);
            assert!(width <= avail, "{width}");
        }
    }

    #[test]
    fn what_is_open_stays() {
        let held = Held { team: true, mcp: true, mode: true };
        let fit = fit(0.0, CHIPS, 7, 8, held);
        assert!(fit.team && fit.mcp && fit.mode);
    }
}
