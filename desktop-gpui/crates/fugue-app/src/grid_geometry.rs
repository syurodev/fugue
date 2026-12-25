//! The slot grid as rectangles, and the way from one layout to the next (FUG-634). Pure: the model and the size of
//! the grid go in, rectangles come out, so every rule of the movement is checked without a window.
//!
//! A change takes each slot from the rectangle it is drawn at to the one the model gives it now. Rectangles are in the
//! area right of the rail, which the sidebar and the grid share and which a sidebar movement does not resize: the grid
//! starts `left` into it (`Stand::beside`), so the sidebar's room is one more thing a change moves, and the sidebar's
//! place is that of the grid's left edge (`Side`). A slot that is new
//! starts folded into a boundary between its neighbours, and one that was closed ends folded into one (`Fold`); both
//! are a rectangle of minus one gap on that axis, so every gap stays one gap wide while the others give way. A
//! maximized slot takes the whole grid and the others fade where they are.

use fugue_store::{GridColumn, SlotId};

/// A rectangle in the grid's own pixels, from its top left corner.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Rect {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
}

impl Rect {
    fn towards(self, to: Self, t: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Self { x: mix(self.x, to.x), y: mix(self.y, to.y), w: mix(self.w, to.w), h: mix(self.h, to.h) }
    }
}

pub(crate) type Layout = Vec<(SlotId, Rect)>;

fn find(layout: &[(SlotId, Rect)], id: SlotId) -> Option<Rect> {
    layout.iter().find(|(at, _)| *at == id).map(|(_, rect)| *rect)
}

/// `v` on a whole device pixel, ties going down as GPUI's do (`round_half_toward_zero`); no length here is negative.
pub(crate) fn on_device(v: f32, scale: f32) -> f32 {
    (v * scale - 0.5).ceil() / scale
}

/// Where the model puts every slot in a grid of `width` by `height`: the columns and their rows share the room left by
/// the gaps in proportion to their weights, which is what the flex layout of the grid at rest does. Edges land on whole
/// device pixels (`scale` of them to one of the grid's), as the layout engine rounds them, so a movement ends exactly
/// where the grid at rest stands and no text wraps again there.
pub(crate) fn slot_rects(columns: &[GridColumn], width: f32, height: f32, gap: f32, scale: f32) -> Layout {
    let snap = |v: f32| on_device(v, scale);
    let share = |room: f32, count: usize, total: f32| (room - gap * count.saturating_sub(1) as f32).max(0.0) / total.max(f32::EPSILON);
    let unit_x = share(width, columns.len(), columns.iter().map(|c| c.weight).sum());
    let mut layout = Vec::new();
    let mut x = 0.0;
    for column in columns {
        let w = column.weight * unit_x;
        let unit_y = share(height, column.rows.len(), column.rows.iter().map(|c| c.weight).sum());
        let mut y = 0.0;
        for cell in &column.rows {
            let h = cell.weight * unit_y;
            layout.push((cell.slot.id, Rect { x: snap(x), y: snap(y), w: snap(x + w) - snap(x), h: snap(y + h) - snap(y) }));
            y += h + gap;
        }
        x += w + gap;
    }
    layout
}

/// Where a layout puts the slots and which of them shows: while one is maximized it has the whole grid, and the others
/// keep their own places, unseen.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Stand {
    pub(crate) rects: Layout,
    maximized: Option<SlotId>,
    /// Where the grid starts: the room the sidebar and its gap take, none while it is hidden.
    pub(crate) left: f32,
}

impl Stand {
    pub(crate) fn of(columns: &[GridColumn], maximized: Option<SlotId>, width: f32, height: f32, gap: f32, scale: f32) -> Self {
        let mut rects = slot_rects(columns, width, height, gap, scale);
        for (_, rect) in rects.iter_mut().filter(|(id, _)| Some(*id) == maximized) {
            *rect = Rect { x: 0.0, y: 0.0, w: on_device(width, scale), h: on_device(height, scale) };
        }
        Self { rects, maximized, left: 0.0 }
    }

    /// The same layout in a grid that starts `left` into the area, after the sidebar.
    pub(crate) fn beside(mut self, left: f32) -> Self {
        for (_, rect) in &mut self.rects {
            rect.x += left;
        }
        self.left = left;
        self
    }

    /// The sidebar as it stands at rest in this layout.
    fn side(&self) -> Side {
        Side { left: self.left, alpha: if self.left > 0.0 { 1.0 } else { 0.0 } }
    }

    fn alpha(&self, id: SlotId) -> f32 {
        if self.maximized.is_some_and(|front| front != id) {
            0.0
        } else {
            1.0
        }
    }
}

/// Where a body `laid` wide starts, from the left of a room now `now` wide. A body whose rows get no wider than `column`
/// keeps them where a body at rest in that room has them, so they start where they stood, whether the room grows or
/// shrinks, and no line loses its start. Any other body fills its width: it is centred, but never starts left of the room.
pub(crate) fn body_left(now: f32, laid: f32, column: Option<f32>) -> f32 {
    let left = match column {
        Some(column) => {
            let margin = |room: f32| ((room - column) / 2.0).max(0.0);
            margin(now) - margin(laid)
        }
        None => ((now - laid) / 2.0).max(0.0),
    };
    left.round()
}

/// The boundary a slot comes out of or goes into: along the columns when its whole column is new or goes, else along
/// the rows of its column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Fold {
    across: bool,
    /// The nearest slot before the boundary that is in both layouts; none at the grid's left or top edge.
    prev: Option<SlotId>,
    /// For a fold between rows, a slot of the same column that is in both layouts: it gives the column's place.
    mate: Option<SlotId>,
}

impl Fold {
    /// The fold of slot `id` of `columns`, where `survives` says which slots the other layout has too.
    fn of(columns: &[GridColumn], id: SlotId, survives: impl Fn(SlotId) -> bool) -> Self {
        let ids = |column: &GridColumn| column.rows.iter().map(|cell| cell.slot.id).collect::<Vec<_>>();
        let survivor = |column: &GridColumn| ids(column).into_iter().rfind(|i| survives(*i));
        let at = columns.iter().position(|column| ids(column).contains(&id)).unwrap_or(0);
        let own = columns.get(at).map(ids).unwrap_or_default();
        match own.iter().copied().find(|i| *i != id && survives(*i)) {
            Some(mate) => {
                let above = own.iter().copied().take_while(|i| *i != id).filter(|i| survives(*i)).last();
                Self { across: false, prev: above, mate: Some(mate) }
            }
            None => Self { across: true, prev: columns.iter().take(at).rev().find_map(survivor), mate: None },
        }
    }

    /// The folded rectangle in the layout `other`, whose grid starts at `left`; `own` gives what the fold leaves as it is.
    fn rect(&self, own: Rect, other: &[(SlotId, Rect)], gap: f32, left: f32) -> Rect {
        let prev = self.prev.and_then(|id| find(other, id));
        if self.across {
            let x = prev.map_or(left, |r| r.x + r.w + gap);
            Rect { x, w: -gap, ..own }
        } else {
            let y = prev.map_or(0.0, |r| r.y + r.h + gap);
            let column = self.mate.and_then(|id| find(other, id)).unwrap_or(own);
            Rect { x: column.x, w: column.w, y, h: -gap }
        }
    }
}

/// The sidebar as drawn in a frame of a change: where the grid starts, a gap past the sidebar's right edge, and how
/// much of the sidebar shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Side {
    pub(crate) left: f32,
    pub(crate) alpha: f32,
}

/// One slot as drawn in a frame of a change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Shown {
    pub(crate) id: SlotId,
    pub(crate) rect: Rect,
    pub(crate) alpha: f32,
}

/// One slot on its way. `gone` holds what a closed slot still draws.
pub(crate) struct Piece<K> {
    pub(crate) id: SlotId,
    pub(crate) from: Rect,
    from_alpha: f32,
    /// It came with a change that is still on its way: it never stood at a size of its own.
    pub(crate) born: bool,
    /// A maximize or a restore is fading it where it stands: it takes no input.
    pub(crate) veiled: bool,
    pub(crate) gone: Option<(Fold, K)>,
}

/// A change of the layout on its way: `C` is its clock and `K` what a closed slot keeps until it has folded away.
pub(crate) struct Moving<C, K> {
    pub(crate) clock: C,
    /// The layout this movement leads to. Any other layout ends it.
    targets: Stand,
    /// The slot the user acted on: it is drawn over the others.
    pub(crate) lead: SlotId,
    pub(crate) pieces: Vec<Piece<K>>,
    /// What the last frame drew, which the next change starts from.
    pub(crate) drawn: Vec<Shown>,
    side_from: Side,
    pub(crate) side_drawn: Side,
}

/// The two ends of a change: the layout before and after it, as the model's columns and as what stands where.
pub(crate) struct Change<'a> {
    pub(crate) before: &'a [GridColumn],
    pub(crate) before_stand: &'a Stand,
    pub(crate) after: &'a [GridColumn],
    pub(crate) after_stand: Stand,
    pub(crate) gap: f32,
    pub(crate) lead: SlotId,
}

impl<K> Piece<K> {
    /// Whether its body keeps the whole size it was laid out at, to be clipped: a new or closed slot is not squeezed
    /// into a few pixels. A slot that stays has a body as tall as its frame.
    pub(crate) fn keeps_height(&self) -> bool {
        self.born || self.gone.is_some()
    }
}

impl<C, K> Moving<C, K> {
    /// The movement of `change`, taken over from the one still on its way (`previous`, which leads to the layout before
    /// the change). `kept` holds, for every slot of the layout before, what to draw if the change closed it.
    pub(crate) fn new(clock: C, previous: Option<Self>, change: Change<'_>, kept: Vec<(SlotId, K)>) -> Self {
        let Change { before, before_stand, after, after_stand, gap, lead } = change;
        let before_rects = &before_stand.rects;
        let (drawn, carried, side) = match previous {
            Some(previous) => (previous.drawn, previous.pieces, previous.side_drawn),
            None => {
                let at_rest = before_rects.iter().map(|(id, rect)| Shown { id: *id, rect: *rect, alpha: before_stand.alpha(*id) });
                (at_rest.collect(), Vec::new(), before_stand.side())
            }
        };
        let shown = |id: SlotId| drawn.iter().find(|s| s.id == id).copied();
        let stays = |id: SlotId| find(&after_stand.rects, id).is_some();
        let born: Vec<SlotId> = carried.iter().filter(|p| p.born).map(|p| p.id).collect();
        let mut pieces = Vec::new();
        // Closed by an earlier change and still folding: it goes on from where it is.
        for piece in carried {
            if let (Some((fold, kept)), Some(at)) = (piece.gone, shown(piece.id)) {
                pieces.push(Piece {
                    id: piece.id,
                    from: at.rect,
                    from_alpha: at.alpha,
                    born: false,
                    veiled: false,
                    gone: Some((fold, kept)),
                });
            }
        }
        for (id, kept) in kept {
            if let Some(at) = shown(id).filter(|_| !stays(id)) {
                let fold = Fold::of(before, id, stays);
                pieces.push(Piece { id, from: at.rect, from_alpha: at.alpha, born: false, veiled: false, gone: Some((fold, kept)) });
            }
        }
        // A fold whose neighbour has closed since moves on to that neighbour's own.
        let folds: Vec<(SlotId, Fold)> = pieces.iter().filter_map(|p| p.gone.as_ref().map(|(fold, _)| (p.id, *fold))).collect();
        for (fold, _) in pieces.iter_mut().filter_map(|p| p.gone.as_mut()) {
            for _ in 0..folds.len() {
                let Some(prev) = fold.prev.filter(|id| !stays(*id)) else { break };
                fold.prev = folds.iter().find(|(id, _)| *id == prev).and_then(|(_, f)| f.prev);
            }
        }
        let existing: Layout = before_rects.iter().filter_map(|(id, _)| shown(*id).map(|s| (*id, s.rect))).collect();
        for (id, target) in &after_stand.rects {
            let (from, from_alpha) = match shown(*id) {
                Some(at) => (at.rect, at.alpha),
                None => (Fold::of(after, *id, |i| find(&existing, i).is_some()).rect(*target, &existing, gap, side.left), 0.0),
            };
            let born = born.contains(id) || shown(*id).is_none();
            // A new slot fades in by itself and is not veiled for it.
            let veiled = after_stand.alpha(*id) < 1.0 || (!born && from_alpha < 1.0);
            pieces.push(Piece { id: *id, from, from_alpha, born, veiled, gone: None });
        }
        pieces.sort_by_key(|piece| piece.id == lead);
        let mut moving = Self { clock, targets: after_stand, lead, pieces, drawn: Vec::new(), side_from: side, side_drawn: side };
        moving.drawn = moving.frame(0.0, 0.0, gap);
        moving
    }

    /// Every piece `place` of the way and `fade` of the fade, in the order they are drawn: the lead last.
    pub(crate) fn frame(&self, place: f32, fade: f32, gap: f32) -> Vec<Shown> {
        self.pieces
            .iter()
            .map(|piece| {
                let (to, to_alpha) = match &piece.gone {
                    Some((fold, _)) => (fold.rect(piece.from, &self.targets.rects, gap, self.targets.left), 0.0),
                    None => (self.target(piece.id).unwrap_or(piece.from), self.targets.alpha(piece.id)),
                };
                let alpha = piece.from_alpha + (to_alpha - piece.from_alpha) * fade;
                Shown { id: piece.id, rect: piece.from.towards(to, place), alpha }
            })
            .collect()
    }

    /// The sidebar `place` of the way and `fade` of the fade.
    pub(crate) fn side(&self, place: f32, fade: f32) -> Side {
        let (from, to) = (self.side_from, self.targets.side());
        Side { left: from.left + (to.left - from.left) * place, alpha: from.alpha + (to.alpha - from.alpha) * fade }
    }

    /// Whether the sidebar shows anywhere along this movement.
    pub(crate) fn shows_side(&self) -> bool {
        self.side_from.left > 0.0 || self.targets.left > 0.0
    }

    pub(crate) fn target(&self, id: SlotId) -> Option<Rect> {
        find(&self.targets.rects, id)
    }
}

/// The movement that still holds: none behind the vault gate, and none once the layout is not the one it leads to
/// (a change from the keyboard, a gutter, a resize of the window). Ending it drops everything it kept, at once.
pub(crate) fn current<'a, C, K>(moving: &'a mut Option<Moving<C, K>>, gated: bool, layout: &Stand) -> Option<&'a mut Moving<C, K>> {
    if moving.as_ref().is_some_and(|m| gated || m.targets != *layout) {
        *moving = None;
    }
    moving.as_mut()
}

#[cfg(test)]
#[path = "grid_geometry_tests.rs"]
mod tests;
