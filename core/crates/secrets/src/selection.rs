//! Joins the candidates into ordered spans that do not overlap.

use crate::detector::Finding;

pub(crate) struct Candidate {
    pub(crate) finding: Finding,
    pub(crate) priority: u8,
}

/// Overlapping spans are unioned under the highest priority, so no recognised secret is masked in
/// part. The sort is stable: equal spans keep the order of the patterns.
pub(crate) fn select(mut candidates: Vec<Candidate>) -> Vec<Finding> {
    candidates
        .sort_by(|a, b| a.finding.start.cmp(&b.finding.start).then(b.finding.end.cmp(&a.finding.end)).then(b.priority.cmp(&a.priority)));
    let mut selected = Vec::new();
    let mut current: Option<Candidate> = None;
    for next in candidates {
        match &mut current {
            Some(held) if next.finding.start < held.finding.end => {
                held.finding.end = held.finding.end.max(next.finding.end);
                if next.priority > held.priority {
                    held.finding.kind = next.finding.kind;
                    held.priority = next.priority;
                }
            }
            _ => selected.extend(current.replace(next).map(|done| done.finding)),
        }
    }
    selected.extend(current.map(|done| done.finding));
    selected
}
