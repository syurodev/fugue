//! A slot that changes module (FUG-638). The model changes at once and the new view is the real one from the first
//! frame, with the focus and the clicks; what was there is kept as a picture under it, which fades out as the new one
//! fades in over it (`ui_kit::Swap`). Only the pointer starts one.
//!
//! The picture is what a closed slot keeps (`grid_motion.rs`): it takes no press or focus, and a view that is drawn
//! elsewhere by now is not drawn in it. It goes at once with the vault gate, with a key, and with any other change of
//! what its slot shows.

use fugue_store::{SlotId, SlotKind};
use gpui::prelude::*;
use gpui::{div, AnyElement, Context, SharedString, Task, Window};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{screen_px, Leaves, Swap, SwapAt};

use crate::frame::AppFrame;
use crate::kept::Kept;
use crate::rail::rail_place;

/// What a slot shows: its module, and for a Session the session or the new-session draft.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Shows {
    pub(crate) kind: SlotKind,
    pub(crate) session: Option<String>,
    pub(crate) draft: bool,
}

pub(crate) struct Switch {
    /// What arrives. The switch ends when the slot shows anything else.
    pub(crate) shows: Shows,
    pub(crate) leaving: Option<Kept>,
    pub(crate) swap: Swap,
    /// Which switch of this window it is, for the timer that drops it.
    number: u64,
    /// A window that draws no frame must not keep the picture, so a timer drops it too.
    _expiry: Task<()>,
    /// What the last frame drew: the body, and the header with whether it had old names.
    #[cfg(test)]
    drawn: Option<(SwapAt, Option<(SwapAt, bool)>)>,
}

/// The header on its way in, for as long as the body is, and the old names while they leave.
pub(crate) struct HeaderSwap {
    pub(crate) at: SwapAt,
    pub(crate) gone: Option<(Lucide, SharedString, SharedString)>,
}

impl AppFrame {
    fn shows(&self, slot: SlotId) -> Option<Shows> {
        let kind = self.grid.slot(slot)?.kind;
        let session = self.grid.session_in(slot).map(str::to_owned);
        Some(Shows { kind, session, draft: self.draft_slot == Some(slot) })
    }

    /// Starts a switch in every slot of `kept` whose module has changed since it was kept, and returns the others.
    pub(crate) fn start_switches(&mut self, kept: Vec<(SlotId, Kept)>, window: &mut Window, cx: &mut Context<Self>) -> Vec<(SlotId, Kept)> {
        let mut same = Vec::new();
        for (id, kept) in kept {
            match self.shows(id) {
                Some(shows) if shows.kind != kept.kind() => self.start_switch(id, kept, shows, window, cx),
                _ => same.push((id, kept)),
            }
        }
        same
    }

    fn start_switch(&mut self, id: SlotId, kept: Kept, shows: Shows, window: &mut Window, cx: &mut Context<Self>) {
        let (now, reduced) = (cx.background_executor().now(), cx.reduce_motion());
        let below = rail_place(shows.kind) >= rail_place(kept.kind());
        let was = kept.shows();
        let earlier = self.switches.remove(&id).filter(|switch| switch.shows == was);
        let (swap, leaving) = match earlier {
            None => (Swap::new(now, below), Some(kept)),
            Some(earlier) => {
                let back = earlier.leaving.as_ref().is_some_and(|leaving| leaving.shows() == shows);
                let (swap, leaves) = earlier.swap.onto(now, back, below, reduced);
                let leaving = match leaves {
                    Leaves::Earlier => earlier.leaving,
                    Leaves::Newer => Some(kept),
                    Leaves::Nothing => None,
                };
                (swap, leaving)
            }
        };
        let leaving = leaving.map(|mut kept| {
            self.deafen(&mut kept, window, cx);
            kept
        });
        self.switch_number += 1;
        let number = self.switch_number;
        let length = swap.length(reduced);
        let expiry = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(length).await;
            this.update(cx, |this, cx| {
                if this.switches.get(&id).is_some_and(|switch| switch.number == number) {
                    this.switches.remove(&id);
                    cx.notify();
                }
            })
            .ok();
        });
        let switch = Switch {
            shows,
            leaving,
            swap,
            number,
            _expiry: expiry,
            #[cfg(test)]
            drawn: None,
        };
        self.switches.insert(id, switch);
    }

    /// `body` as slot `id` draws it: under a switch, over the picture of what leaves; the header's parts for it go into
    /// `header`.
    pub(crate) fn switched(
        &mut self,
        id: SlotId,
        header: &mut Option<HeaderSwap>,
        body: AnyElement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(mut switch) = self.switches.remove(&id) else { return body };
        // The keyboard stays instant, and what is asked for by another way than a switch shows as it is.
        if window.last_input_was_keyboard() || self.shows(id).as_ref() != Some(&switch.shows) {
            return body;
        }
        let Some(at) = switch.swap.at(window, cx) else { return body };
        // A view that another slot draws by now is gone from this one for good.
        switch.leaving = switch.leaving.filter(|kept| !self.drawn_elsewhere(kept));
        let leaving = switch.leaving.as_ref().filter(|_| at.leaving > 0.0);
        *header = Some(HeaderSwap { at, gone: leaving.map(Kept::header_names) });
        #[cfg(test)]
        {
            switch.drawn = Some((at, header.as_ref().map(|header| (header.at, header.gone.is_some()))));
        }
        let under = leaving.map(|kept| {
            let picture = self.closed_body(kept, window, cx);
            let held = div().absolute().inset_0().flex().flex_col().opacity(at.leaving).child(picture);
            let held = held.when_some(kept.deaf_handle(), |el, handle| el.track_focus(handle));
            // Over the picture and under the new view, which so takes the clicks and nothing falls through.
            [held.into_any_element(), div().absolute().inset_0().occlude().into_any_element()]
        });
        // Moved, not resized: its text wraps as it does at rest.
        let shift = f32::from(at.shift);
        let over = div().absolute().left_0().right_0().top(screen_px(shift)).bottom(screen_px(-shift));
        let over = over.flex().flex_col().opacity(at.arriving).child(body);
        self.switches.insert(id, switch);
        let room = div().relative().flex().flex_col().flex_1().min_h_0().overflow_hidden();
        room.children(under.into_iter().flatten()).child(over).into_any_element()
    }
}

#[cfg(test)]
#[path = "module_switch_tests.rs"]
mod tests;
