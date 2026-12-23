//! What the agent panel lists for one vendor (FUG-578), as plain values: the recent models, the host's rows and its
//! "More" rows, the line that says why a group cannot be picked, and "Custom model…". Nothing here decides what may be
//! picked: a row is pickable when the host gave its group no reason.

use fugue_store::{ModelGroup, ModelRow};

/// The heights of the rows, in design pixels, so the panel knows its height before it draws.
pub(crate) const LABEL_H: f32 = 24.0;
pub(crate) const ROW_H: f32 = 32.0;
pub(crate) const CUSTOM_INPUT_H: f32 = 40.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Item {
    Label(&'static str),
    /// The host's reason for a group that cannot be picked, or that a listing runs.
    Reason(String),
    Model {
        id: String,
        label: String,
        sub: String,
        checked: bool,
        enabled: bool,
        more: bool,
    },
    Empty,
    /// "Custom model…", or the field it opened.
    Custom {
        editing: bool,
    },
}

impl Item {
    pub(crate) fn height(&self) -> f32 {
        match self {
            Self::Label(_) | Self::Reason(_) => LABEL_H,
            Self::Custom { editing: true } => CUSTOM_INPUT_H,
            Self::Model { .. } | Self::Empty | Self::Custom { .. } => ROW_H,
        }
    }

    /// True for a row the arrows stop on and Enter picks.
    pub(crate) fn pickable(&self) -> bool {
        matches!(self, Self::Model { enabled: true, .. } | Self::Custom { editing: false })
    }
}

pub(crate) struct Listing<'a> {
    pub(crate) group: Option<&'a ModelGroup>,
    /// The vendor's recent models; empty when the tab is not the vendor in use.
    pub(crate) recent: &'a [String],
    pub(crate) query: &'a str,
    pub(crate) editing_custom: bool,
}

pub(crate) fn items(listing: &Listing, checked: impl Fn(&ModelRow) -> bool) -> Vec<Item> {
    let mut out = Vec::new();
    let Some(group) = listing.group else {
        return vec![Item::Reason("Loading models...".into())];
    };
    let enabled = group.reason.is_empty();
    if !group.reason.is_empty() {
        out.push(Item::Reason(group.reason.clone()));
    } else if group.loading {
        out.push(Item::Reason("Loading models...".into()));
    }
    let query = listing.query.trim().to_lowercase();
    let matches = |r: &&ModelRow| query.is_empty() || r.label.to_lowercase().contains(&query) || r.id.to_lowercase().contains(&query);
    let row = |r: &ModelRow, more: bool| Item::Model {
        id: r.id.clone(),
        label: r.label.clone(),
        sub: r.sub.clone(),
        checked: checked(r),
        enabled,
        more,
    };
    if query.is_empty() {
        let recent: Vec<&ModelRow> =
            listing.recent.iter().filter_map(|id| group.rows.iter().chain(&group.more).find(|r| &r.id == id)).collect();
        if !recent.is_empty() {
            out.push(Item::Label("Recent"));
            out.extend(recent.into_iter().map(|r| row(r, false)));
        }
    }
    let rows: Vec<&ModelRow> = group.rows.iter().filter(matches).collect();
    let more: Vec<&ModelRow> = group.more.iter().filter(matches).collect();
    if !rows.is_empty() {
        out.push(Item::Label("All models"));
        out.extend(rows.iter().map(|r| row(r, false)));
    }
    if !more.is_empty() {
        out.push(Item::Label("More"));
        out.extend(more.iter().map(|r| row(r, true)));
    }
    if rows.is_empty() && more.is_empty() && !query.is_empty() {
        out.push(Item::Empty);
    }
    if enabled {
        out.push(Item::Custom { editing: listing.editing_custom });
    }
    out
}

/// The next pickable row from `from` going `step` (1 or -1); `from` is `None` before the first arrow.
pub(crate) fn step(items: &[Item], from: Option<usize>, step: isize) -> Option<usize> {
    let pickable: Vec<usize> = (0..items.len()).filter(|ix| items[*ix].pickable()).collect();
    let last = pickable.len().checked_sub(1)?;
    let at = from.and_then(|ix| pickable.iter().position(|p| *p == ix));
    let next = match at {
        Some(at) => (at as isize + step).clamp(0, last as isize) as usize,
        None if step > 0 => 0,
        None => last,
    };
    Some(pickable[next])
}

#[cfg(test)]
mod tests {
    use super::*;
    use fugue_store::VendorKind;

    fn model(id: &str) -> ModelRow {
        ModelRow { is_default: false, id: id.into(), label: id.to_uppercase(), sub: String::new(), checked: false }
    }

    fn group(reason: &str) -> ModelGroup {
        ModelGroup {
            vendor: VendorKind::Claude,
            title: "Claude".into(),
            reason: reason.into(),
            rows: vec![model("a"), model("b")],
            more: vec![model("old")],
            loading: false,
        }
    }

    fn listing<'a>(group: &'a ModelGroup, recent: &'a [String], query: &'a str) -> Vec<Item> {
        items(&Listing { group: Some(group), recent, query, editing_custom: false }, |_| false)
    }

    #[test]
    fn recent_then_all_then_more_then_custom_and_search_drops_recent() {
        let g = group("");
        let recent = vec!["b".to_owned(), "gone".to_owned()];
        let names: Vec<String> = listing(&g, &recent, "")
            .iter()
            .map(|item| match item {
                Item::Label(l) => format!("#{l}"),
                Item::Model { id, .. } => id.clone(),
                Item::Custom { .. } => "custom".into(),
                Item::Reason(_) | Item::Empty => "?".into(),
            })
            .collect();
        assert_eq!(names, ["#Recent", "b", "#All models", "a", "b", "#More", "old", "custom"]);
        assert!(listing(&g, &recent, "old").iter().all(|i| !matches!(i, Item::Label("Recent"))));
        assert!(listing(&g, &recent, "zzz").contains(&Item::Empty));
    }

    #[test]
    fn a_group_with_a_reason_has_nothing_to_pick_and_the_arrows_skip_labels() {
        let dim = group("Signed out");
        let list = listing(&dim, &[], "");
        assert_eq!(step(&list, None, 1), None);
        let g = group("");
        let list = listing(&g, &[], "");
        let first = step(&list, None, 1);
        assert_eq!(first, Some(1));
        assert_eq!(step(&list, first, 1), Some(2));
        assert_eq!(step(&list, Some(2), 1), Some(4), "the More label is skipped");
        assert_eq!(step(&list, first, -1), first);
    }
}
