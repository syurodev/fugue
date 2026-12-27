//! What the model panel lists for one vendor (FUG-578, FUG-607), as plain values: the line that says why a group cannot
//! be picked, the host's rows, "More models" with its rows and "Custom model…". Typing filters all of them into one
//! list. Nothing here decides what may be picked: a row is pickable when the host gave its group no reason.

use fugue_store::{ModelGroup, ModelRow};
use ui_kit::{PANEL_LABEL_H, PANEL_ROW_H};

pub(crate) const CUSTOM_INPUT_H: f32 = 40.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Item {
    /// The host's reason for a group that cannot be picked, or that a listing runs.
    Reason(String),
    Model {
        id: String,
        label: String,
        sub: String,
        checked: bool,
        enabled: bool,
    },
    /// "More models", which shows or folds the rest.
    More {
        open: bool,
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
            Self::Reason(_) => PANEL_LABEL_H,
            Self::Custom { editing: true } => CUSTOM_INPUT_H,
            Self::Model { .. } | Self::More { .. } | Self::Empty | Self::Custom { .. } => PANEL_ROW_H,
        }
    }

    /// True for a row the arrows stop on and Enter picks.
    pub(crate) fn pickable(&self) -> bool {
        matches!(self, Self::Model { enabled: true, .. } | Self::More { .. } | Self::Custom { editing: false })
    }
}

pub(crate) struct Listing<'a> {
    pub(crate) group: Option<&'a ModelGroup>,
    pub(crate) query: &'a str,
    /// The user's choice for "More models"; `None` opens it when the model in use is in there.
    pub(crate) more_open: Option<bool>,
    pub(crate) editing_custom: bool,
}

pub(crate) fn items(listing: &Listing) -> Vec<Item> {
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
    let row = |r: &ModelRow| Item::Model { id: r.id.clone(), label: r.label.clone(), sub: r.sub.clone(), checked: r.checked, enabled };
    let rows = group.rows.iter().filter(matches).map(row);
    let custom = enabled.then_some(Item::Custom { editing: listing.editing_custom });
    if query.is_empty() {
        out.extend(rows);
        if !group.more.is_empty() || enabled {
            let open = listing.more_open.unwrap_or_else(|| group.more.iter().any(|r| r.checked));
            out.push(Item::More { open });
            if open {
                out.extend(group.more.iter().map(row));
                out.extend(custom);
            }
        }
    } else {
        let before = out.len();
        out.extend(rows);
        out.extend(group.more.iter().filter(matches).map(row));
        if out.len() == before {
            out.push(Item::Empty);
        }
        out.extend(custom);
    }
    out
}

/// True for a tab with nothing to pick (its vendor is not served, not installed or signed out): there is no effort to
/// set on it either. A group whose listing only failed still has rows.
pub(crate) fn offers_nothing(group: &ModelGroup) -> bool {
    !group.reason.is_empty() && group.rows.is_empty() && group.more.is_empty()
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

/// The row of the model in use.
pub(crate) fn checked(items: &[Item]) -> Option<usize> {
    items.iter().position(|item| matches!(item, Item::Model { checked: true, enabled: true, .. }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fugue_store::VendorKind;

    fn model(id: &str, checked: bool) -> ModelRow {
        ModelRow { is_default: false, id: id.into(), label: id.to_uppercase(), sub: String::new(), checked }
    }

    fn group(reason: &str) -> ModelGroup {
        ModelGroup {
            vendor: VendorKind::Claude,
            title: "Claude".into(),
            reason: reason.into(),
            rows: vec![model("a", true), model("b", false)],
            more: vec![model("old", false)],
            loading: false,
        }
    }

    fn listing(group: &ModelGroup, query: &str, more_open: Option<bool>) -> Vec<String> {
        items(&Listing { group: Some(group), query, more_open, editing_custom: false })
            .iter()
            .map(|item| match item {
                Item::Model { id, .. } => id.clone(),
                Item::More { open } => format!("more:{open}"),
                Item::Custom { .. } => "custom".into(),
                Item::Empty => "none".into(),
                Item::Reason(_) => "reason".into(),
            })
            .collect()
    }

    #[test]
    fn the_rest_and_the_custom_model_fold_under_more() {
        let g = group("");
        assert_eq!(listing(&g, "", None), ["a", "b", "more:false"]);
        assert_eq!(listing(&g, "", Some(true)), ["a", "b", "more:true", "old", "custom"]);
        let mut used = group("");
        used.more[0].checked = true;
        assert_eq!(listing(&used, "", None), ["a", "b", "more:true", "old", "custom"], "the model in use is in sight");
    }

    #[test]
    fn typing_filters_every_row_into_one_list() {
        let g = group("");
        assert_eq!(listing(&g, " OL ", None), ["old", "custom"]);
        assert_eq!(listing(&g, "zzz", None), ["none", "custom"]);
    }

    #[test]
    fn only_a_tab_with_a_reason_and_no_row_offers_nothing() {
        let mut g = group("Not served by this host yet");
        assert!(!offers_nothing(&g), "a failed listing keeps its rows");
        g.rows.clear();
        g.more.clear();
        assert!(offers_nothing(&g));
        g.reason.clear();
        assert!(!offers_nothing(&g), "a listing that runs has no row yet");
    }

    #[test]
    fn a_group_with_a_reason_has_no_model_to_pick_and_the_arrows_skip_words() {
        let dim = items(&Listing { group: Some(&group("Signed out")), query: "b", more_open: None, editing_custom: false });
        assert_eq!(step(&dim, None, 1), None);
        assert_eq!(checked(&dim), None);
        let list = items(&Listing { group: Some(&group("")), query: "", more_open: None, editing_custom: false });
        assert_eq!(checked(&list), Some(0));
        assert_eq!(step(&list, Some(1), 1), Some(2), "More is a row too");
        assert_eq!(step(&list, Some(0), -1), Some(0));
    }
}
