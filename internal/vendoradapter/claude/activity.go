package claude

// Live turn state (vendor-runtime §5.1.1): command_lifecycle, system/status
// and system/thinking_tokens drive Observation.Activity, the complete current
// activity of the running turn. It is never turned into a transcript item and
// never logged; the host keeps it in memory only.

import (
	"encoding/json"

	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendor"
)

const (
	activityQueued     = "queued"
	activityRequesting = "requesting"
	activityRetrying   = "retrying"
	lifecycleQueued    = "queued"
	lifecycleStarted   = "started"
	lifecycleCompleted = "completed"
	lifecycleCancelled = "cancelled"
	lifecycleDiscarded = "discarded"
	lifecycleRefused   = "refused"

	activityCheckingPermission = "checking_permission"
	permissionChecking         = "checking"
	permissionDone             = "done"

	// refusedNoticeText is the fixed sentence of a refused message: the
	// vendor's own wording is never copied into the notice.
	refusedNoticeText = "Claude did not accept this message"
	noticeCodeStatus  = "status"
	noticeLevelWarn   = "warning"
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
	case lifecycleCompleted, lifecycleCancelled, lifecycleDiscarded:
		n.resetActivity()
	case lifecycleRefused:
		n.resetActivity()
		return Observation{Records: []transcript.Item{{
			ID:        "notice-" + n.rawRef(env),
			SessionID: n.session,
			TurnID:    n.currentTurnID(),
			Kind:      transcript.Notice,
			RawRef:    n.rawRef(env),
			Metadata:  transcript.NoticeMetadata{Level: noticeLevelWarn, Code: noticeCodeStatus},
			Content:   transcript.NoticeContent{Text: refusedNoticeText},
		}}}
	default:
		return n.unsupported(env, "command_lifecycle/"+w.State)
	}
	return Observation{}
}

type wirePermissionCheck struct {
	Status string `json:"status"`
}

// normalizePermissionCheck maps system/permission_check_status: while the
// auto-mode classifier weighs a tool call the turn is "checking_permission";
// "done" ends that state. It is never a transcript item.
func (n *Normalizer) normalizePermissionCheck(line []byte, env *envelope) Observation {
	var w wirePermissionCheck
	if json.Unmarshal(line, &w) != nil {
		return n.unsupported(env, "system/permission_check_status")
	}
	switch w.Status {
	case permissionChecking:
		n.setActivityName(activityCheckingPermission)
	case permissionDone:
		if n.activity.Name == activityCheckingPermission {
			n.setActivityName("")
		}
	default:
		return n.unsupported(env, "system/permission_check_status/"+w.Status)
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
	case roleAssistant, roleUser, "stream_event":
		n.status = nil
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
	obs.Updates = append(n.abandonedCompaction(), n.abandonedSubagents()...)
	n.activity = vendor.Activity{}
	n.reportActivity(&obs)
	return obs
}
