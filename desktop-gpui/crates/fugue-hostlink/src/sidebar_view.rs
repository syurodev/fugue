//! How the sidebar's sessions are ordered and which of them its activity filter lets through (FUG-693). The host does
//! both; this is what the client asks for and keeps in the preferences. A stored word this client does not know is the
//! default.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SessionOrder {
    #[default]
    Created,
    Activity,
    Name,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Recency {
    #[default]
    All,
    Today,
    Week,
    Month,
}

impl SessionOrder {
    pub const ALL: [Self; 3] = [Self::Created, Self::Activity, Self::Name];

    /// The words of the menu.
    pub fn label(self) -> &'static str {
        match self {
            Self::Created => "Created",
            Self::Activity => "Last activity",
            Self::Name => "Name",
        }
    }

    pub(crate) fn stored(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Activity => "activity",
            Self::Name => "name",
        }
    }

    pub(crate) fn from_stored(word: Option<&str>) -> Self {
        Self::ALL.into_iter().find(|order| Some(order.stored()) == word).unwrap_or_default()
    }
}

impl Recency {
    pub const ALL: [Self; 4] = [Self::All, Self::Today, Self::Week, Self::Month];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Today => "Today",
            Self::Week => "7 days",
            Self::Month => "30 days",
        }
    }

    /// The days the host counts by its own clock; zero for no filter, and for "Today", which is a moment.
    pub(crate) fn days(self) -> u32 {
        match self {
            Self::All | Self::Today => 0,
            Self::Week => 7,
            Self::Month => 30,
        }
    }

    pub(crate) fn stored(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Today => "today",
            Self::Week => "7d",
            Self::Month => "30d",
        }
    }

    pub(crate) fn from_stored(word: Option<&str>) -> Self {
        Self::ALL.into_iter().find(|recency| Some(recency.stored()) == word).unwrap_or_default()
    }
}

/// One view of the sidebar, the same for every workspace.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SidebarView {
    pub order: SessionOrder,
    pub recency: Recency,
}

impl SidebarView {
    pub fn is_default(self) -> bool {
        self == Self::default()
    }

    /// What differs from the defaults, in words; `None` when nothing does.
    pub fn summary(self) -> Option<String> {
        let order = match self.order {
            SessionOrder::Created => None,
            SessionOrder::Activity => Some("sorted by last activity"),
            SessionOrder::Name => Some("sorted by name"),
        };
        let recency = match self.recency {
            Recency::All => None,
            Recency::Today => Some("active today"),
            Recency::Week => Some("last 7 days"),
            Recency::Month => Some("last 30 days"),
        };
        let mut said = [order, recency].into_iter().flatten().collect::<Vec<_>>().join(", ");
        let first = said.chars().next()?;
        said.replace_range(..first.len_utf8(), &first.to_uppercase().to_string());
        Some(said)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_word_comes_back_and_an_unknown_one_is_the_default() {
        for order in SessionOrder::ALL {
            assert_eq!(SessionOrder::from_stored(Some(order.stored())), order);
        }
        for recency in Recency::ALL {
            assert_eq!(Recency::from_stored(Some(recency.stored())), recency);
        }
        assert_eq!(SessionOrder::from_stored(Some("group")), SessionOrder::Created);
        assert_eq!(Recency::from_stored(None), Recency::All);
    }

    #[test]
    fn the_summary_names_what_differs() {
        assert_eq!(SidebarView::default().summary(), None);
        let view = SidebarView { order: SessionOrder::Name, recency: Recency::Week };
        assert_eq!(view.summary().as_deref(), Some("Sorted by name, last 7 days"));
        let view = SidebarView { recency: Recency::Today, ..Default::default() };
        assert_eq!(view.summary().as_deref(), Some("Active today"));
    }
}
