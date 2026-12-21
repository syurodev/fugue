package transcript

// The host's wording of the Subagents slot (FUG-548): the client draws these strings as given and holds no
// English of its own (ADR 0004). Only the Transcript view of a run exists on the GPUI client, so there is no
// wording for an events view.

const (
	textRunning      = "Running"
	textInBackground = "In background"
)

// SubagentWording is every fixed text of the Subagents slot and of one run's transcript.
type SubagentWording struct {
	// Title is the slot title; BackLabel returns from a run's transcript to the list.
	Title, BackLabel string
	// EmptyTitle and EmptyDescription fill the list of a session that has no subagent.
	EmptyTitle, EmptyDescription string
	// PromptLabel, ModelPrefix and FinalReportLabel head the prompt row, the model line and the report row of a
	// run's transcript.
	PromptLabel, ModelPrefix, FinalReportLabel string
	// EmptyRunningTitle and EmptyRunningDescription are the empty row of an active run that has no step yet;
	// EmptyIdleTitle and EmptyIdleDescription are those of a run that ended without any.
	EmptyRunningTitle, EmptyRunningDescription string
	EmptyIdleTitle, EmptyIdleDescription       string
	// RunningLabel and BackgroundLabel name the spinner of an active run.
	RunningLabel, BackgroundLabel string
	// StopLabel is the Stop button of an active run; JumpToLatestLabel returns the transcript to its newest row.
	StopLabel, JumpToLatestLabel string
}

// DefaultSubagentWording is the wording of the slot.
func DefaultSubagentWording() SubagentWording {
	return SubagentWording{
		Title: "Subagents", BackLabel: "Back to subagents",
		EmptyTitle:       "No subagents yet",
		EmptyDescription: "Subagents spawned by this session will appear here with their progress and transcript.",
		PromptLabel:      "Prompt", ModelPrefix: "Model", FinalReportLabel: "Final report",
		EmptyRunningTitle:       "Subagent is running",
		EmptyRunningDescription: "Nested tool calls and output will appear here as the vendor reports them.",
		EmptyIdleTitle:          "No transcript steps recorded",
		EmptyIdleDescription:    "This vendor did not report nested steps or text output for this subagent.",
		RunningLabel:            textRunning, BackgroundLabel: "Running in background",
		StopLabel: "Stop subagent", JumpToLatestLabel: "Jump to latest",
	}
}

// PhaseLabel is the host's name of a run phase for its status badge; empty for an unknown phase.
func PhaseLabel(phase string) string {
	switch phase {
	case PhaseRunning:
		return textRunning
	case PhaseBackground:
		return textInBackground
	case PhaseFinished:
		return "Finished"
	case PhaseFailed:
		return "Failed"
	case PhaseStopped:
		return "Stopped"
	case PhaseEnded:
		return "Ended"
	}
	return ""
}

// moreRunningLabel is "+N running", the count of the steps in progress besides the one shown; empty for none.
func moreRunningLabel(more int64) string {
	if more <= 0 {
		return ""
	}
	return "+" + itoa(more) + " running"
}
