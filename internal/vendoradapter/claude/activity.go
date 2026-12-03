package claude

// Live turn state (vendor-runtime §5.1.1): command_lifecycle, system/status
// and system/thinking_tokens drive Observation.Activity, the complete current
// activity of the running turn. It is never turned into a transcript item and
// never logged; the host keeps it in memory only.

import (
	"encoding/json"

	"github.com/syurodev/fugue/internal/vendor"
)

const (
	activityQueued     = "queued"
	activityRequesting = "requesting"
	lifecycleQueued    = "queued"
	lifecycleStarted   = "started"
	lifecycleCompleted = "completed"
)

type wireCommandLifecycle struct {
	State string `json:"state"`
}

type wireThinkingTokens struct {
	Estimated int64 `json:"estimated_tokens"`
	Delta     int64 `json:"estimated_tokens_delta"`
}

func (n *Normalizer) normalizeCommandLifecycle(line []byte, env *envelope) Observation {
	var w wireCommandLifecycle
	if json.Unmarshal(line, &w) != nil {
		return n.unsupported(env, "command_lifecycle")
	}
	switch w.State {
	case lifecycleQueued:
		n.setActivityName(activityQueued)
	case lifecycleStarted:
		if n.activity.Name == activityQueued {
			n.setActivityName("")
		}
	case lifecycleCompleted:
		n.activity = vendor.Activity{}
	default:
		return n.unsupported(env, "command_lifecycle/"+w.State)
	}
	return Observation{}
}

// normalizeThinkingTokens adds the event's increment to the turn's count;
// when the CLI sends only the running total, the larger value wins.
func (n *Normalizer) normalizeThinkingTokens(line []byte, env *envelope) Observation {
	var w wireThinkingTokens
	if json.Unmarshal(line, &w) != nil {
		return n.unsupported(env, "system/thinking_tokens")
	}
	switch {
	case w.Delta > 0:
		n.activity.ThinkingTokens += w.Delta
	case w.Estimated > n.activity.ThinkingTokens:
		n.activity.ThinkingTokens = w.Estimated
	}
	return Observation{}
}

func (n *Normalizer) setActivityName(name string) {
	n.activity.Name = name
}

// clearActivityOnOutput ends a "requesting" or status activity once the model
// answers: queued is cleared by started, never by output.
func (n *Normalizer) clearActivityOnOutput(env *envelope) {
	switch env.Type {
	case "assistant", roleUser, "stream_event":
		if n.activity.Name != activityQueued {
			n.activity.Name = ""
		}
	}
}

// reportActivity attaches the activity to the observation when it differs
// from the last one reported.
func (n *Normalizer) reportActivity(obs *Observation) {
	if n.activity == n.reported {
		return
	}
	n.reported = n.activity
	current := n.activity
	obs.Activity = &current
}

// Finish is called once when the process stream ends. It returns the hooks
// that never answered as items with outcome "unknown" and clears the live
// activity; an unfinished hook with no turn to belong to is dropped with it.
func (n *Normalizer) Finish() Observation {
	n.mu.Lock()
	defer n.mu.Unlock()
	obs := Observation{Records: n.abandonedHooks()}
	n.pendingHooks = nil
	n.activity = vendor.Activity{}
	n.reportActivity(&obs)
	return obs
}
