//! The subagent list of the demo (FUG-592): empty, except with `FUGUE_DEMO_BACKGROUND=1`, where it holds the run the
//! demo's SendMessage row resumed, so a press on the background line has something to list. The words are made up here.

use fugue_hostlink::{SubagentAvatar, SubagentList, SubagentRun, SubagentWording};

use crate::env::env_flag;

pub(crate) const DEMO_RUN: &str = "sub-demo";

pub(crate) fn list() -> SubagentList {
    if !env_flag("FUGUE_DEMO_BACKGROUND", false) {
        return SubagentList::default();
    }
    SubagentList {
        runs: vec![SubagentRun {
            id: DEMO_RUN.into(),
            title: "Scan the repo for callers of the old SendMessage path".into(),
            phase: "background".into(),
            phase_label: "In background".into(),
            status_line: "In background \u{00b7} 5 steps \u{00b7} 42s".into(),
            step_count: 5,
            duration_millis: 42_000,
            avatar: SubagentAvatar { initial: "S".into(), tint: 1, status: "active".into() },
            ..Default::default()
        }],
        wording: SubagentWording { title: "Subagents".into(), background_label: "Running in background".into(), ..Default::default() },
        total: 1,
        active_count: 1,
        ..Default::default()
    }
}
