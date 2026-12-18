package vendor

// ContextRefreshEvent names an event that makes the context usage stale.
type ContextRefreshEvent string

// The three events. Each read is a control request to the vendor, so the usage
// is read again on these discrete events only, never on a timer and never per
// streamed token.
const (
	RefreshOnTurnEnd     ContextRefreshEvent = "turn_end"
	RefreshOnCompaction  ContextRefreshEvent = "compaction"
	RefreshOnModelChange ContextRefreshEvent = "model_change"
)

// ContextRefreshPolicy is the host's hint for when a client reads the context
// window usage again. The client holds the previous signals and applies it
// (see the proto comment for the exact algorithm).
type ContextRefreshPolicy struct {
	// TurnStates are the session states in which a turn is still going.
	TurnStates []string
	Events     []ContextRefreshEvent
}

// DefaultContextRefreshPolicy is the policy every session follows.
func DefaultContextRefreshPolicy() ContextRefreshPolicy {
	return ContextRefreshPolicy{
		TurnStates: []string{"running", "awaiting_approval"},
		Events:     []ContextRefreshEvent{RefreshOnTurnEnd, RefreshOnCompaction, RefreshOnModelChange},
	}
}

// MultiAgentCommands names the agy commands that start several model runs
// inside one session (FUG-185). Fugue has no live agy quota signal
// (vendor-runtime §5.3), so a client warns by command name alone. The vendor
// reads a command only as the first word of the prompt; the names are compared
// exactly, so another command that merely starts with one never matches. A
// swarm is parallelism inside one agy session, not a Fugue team.
func MultiAgentCommands(vendorName string) []string {
	if vendorName != vendorAgy {
		return nil
	}
	return []string{"swarm", "teamwork", "run-workflow"}
}
