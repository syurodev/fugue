package vendor

// ContextRefreshPolicy is the host's hint for when a client reads the context
// window usage again. Each read is a control request to the vendor, so it runs
// on discrete events only, never on a timer and never per streamed token.
type ContextRefreshPolicy struct {
	// TurnStates are the session states in which a turn is still going; the
	// usage is stale once the session leaves them for another known state.
	TurnStates []string
	// OnTurnEnd, OnCompaction and OnModelChange name the three events. A model
	// change counts only between two known models.
	OnTurnEnd, OnCompaction, OnModelChange bool
	// Coalesce says a burst of events costs one read: no new read starts while
	// one is in flight.
	Coalesce bool
	// FirstSignalsRefresh is false: the first signals a client sees never
	// refresh, because the usage is read on mount.
	FirstSignalsRefresh bool
}

// DefaultContextRefreshPolicy is the policy every session follows.
func DefaultContextRefreshPolicy() ContextRefreshPolicy {
	return ContextRefreshPolicy{
		TurnStates: []string{"running", "awaiting_approval"},
		OnTurnEnd:  true, OnCompaction: true, OnModelChange: true, Coalesce: true,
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
