//! The subagent list of the demo, so the pill, its card and the slot can be tried without a host. By default it holds
//! one run of each state (FUG-590). With `FUGUE_DEMO_BACKGROUND=1` it holds only the run the demo's SendMessage row
//! resumed, so a press on the background line has something to list (FUG-592). The words are made up here and nothing
//! ticks.

use fugue_hostlink::{SubagentAvatar, SubagentList, SubagentNowBar, SubagentRun, SubagentWording};

use crate::env::env_flag;

pub(crate) const DEMO_RUN: &str = "sub-demo";

pub(crate) fn list() -> SubagentList {
    if env_flag("FUGUE_DEMO_BACKGROUND", false) {
        resumed()
    } else {
        every_state()
    }
}

fn resumed() -> SubagentList {
    SubagentList {
        runs: vec![SubagentRun {
            id: DEMO_RUN.into(),
            title: "Scan the repo for callers of the old SendMessage path".into(),
            phase: "background".into(),
            phase_label: "In background".into(),
            agent_label: "Claude Sonnet 5.5".into(),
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

fn run(id: &str, title: &str, phase: &str, phase_label: &str, status_line: &str, tint: i32) -> SubagentRun {
    let status = match phase {
        "running" | "background" => "active",
        "failed" => "danger",
        _ => "none",
    };
    SubagentRun {
        id: id.into(),
        title: title.into(),
        phase: phase.into(),
        phase_label: phase_label.into(),
        status_line: status_line.into(),
        agent_label: "Claude".into(),
        danger: phase == "failed",
        avatar: SubagentAvatar { initial: title.chars().take(1).collect(), tint, status: status.into() },
        ..SubagentRun::default()
    }
}

fn every_state() -> SubagentList {
    let mut runs = vec![
        run("demo-sub-1", "Audit hostlink allowlist caps", "running", "Running", "Running · 3 steps · 14s", 0),
        run("demo-sub-2", "Write the release notes for the desktop build", "running", "Running", "Running · 1 step · 4s", 1),
        run("demo-sub-3", "Run clippy on the workspace", "failed", "Failed", "Failed · exit status 101", 2),
        run("demo-sub-4", "Summarize the old subagents slot", "finished", "Finished", "Finished · 5 steps · 22s", 1),
        run("demo-sub-5", "Check vault lock gating", "finished", "Finished", "Finished · 2 steps · 6s", 3),
        run("demo-sub-6", "Compare the grid presets", "stopped", "Stopped", "Stopped · 1 step", 0),
        run("demo-sub-7", "List the flaky tests", "finished", "Finished", "Finished · 4 steps · 31s", 2),
    ];
    // The last run keeps the vendor alone: the model of a run is not always known.
    for (run, model) in runs.iter_mut().zip(["Haiku 5.5", "Sonnet 5.5", "Haiku 5.5", "Opus 5.5", "Haiku 5.5", "Sonnet 5.5"]) {
        run.agent_label = format!("Claude {model}");
    }
    runs[0].now = Some(SubagentNowBar {
        mode: "step".into(),
        label: "Searching".into(),
        object: "desktop-gpui/crates/fugue-hostlink/src/allowlist.rs".into(),
        more: 1,
        more_label: "+1 running".into(),
        tooltip: "Searching the allowlist".into(),
        ..SubagentNowBar::default()
    });
    SubagentList {
        total: 7,
        active_count: 2,
        failed_count: 1,
        headline: "7 subagents · 2 running · 1 failed".into(),
        tooltip: "7 subagents: 2 running, 1 failed, 3 finished, 1 stopped".into(),
        aria_label: "Subagents: 7 total, 2 running, 1 failed".into(),
        overflow: 4,
        overflow_label: "+4".into(),
        wording: SubagentWording {
            title: "Subagents".into(),
            back_label: "Subagents".into(),
            empty_title: "No subagents yet".into(),
            running_label: "Running".into(),
            jump_to_latest_label: "Jump to latest".into(),
            ..SubagentWording::default()
        },
        runs,
    }
}
