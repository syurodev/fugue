package claude

// Handlers for the stream-json frames the Claude SDK parity work mapped
// (FUG-187, vendor-runtime §5.1.1): system/api_retry, system/commands_changed
// and the top-level conversation_reset. A frame the normalizer does not use
// stays a notice(unsupported_event); a frame it maps never carries the
// vendor's own error text or headers into a transcript item.

import (
	"encoding/json"
	"fmt"

	"github.com/syurodev/fugue/internal/transcript"
)

const (
	noticeCodeAPIRetry          = "api_retry"
	noticeCodeConversationReset = "conversation_reset"
	apiRetryNoticeText          = "Claude is retrying the request"
	conversationResetText       = "Conversation reset"
)

type wireAPIRetry struct {
	Error       string `json:"error"`
	ErrorStatus *int   `json:"error_status"`
	Attempt     *int   `json:"attempt"`
	MaxRetries  *int   `json:"max_retries"`
}

type wireCommandsChanged struct {
	SlashCommands         []string `json:"slash_commands"`
	TerminalSlashCommands []string `json:"terminal_slash_commands"`
	// Commands is a list of names (older builds) or of objects (claude
	// 2.1.346, FUG-337); changedCommands picks the shape it can read.
	Commands json.RawMessage `json:"commands"`
}

// isSilentSystemFrame reports the system subtypes the transcript already
// represents another way: each one is vendor bookkeeping whose content shows
// through a recorded row, so a second item would only duplicate it.
func isSilentSystemFrame(subtype string) bool {
	switch subtype {
	case "task_updated", "background_tasks_changed":
		// The subagent item already carries a task's end (task_notification
		// maps it) and the roster of running tasks follows from its start and
		// end frames, so a status patch and a roster change add nothing.
		return true
	case "hook_progress":
		// A hook's progress tick carries nothing the started/answered pair does
		// not already show; the pending run keeps waiting for its response.
		return true
	case "local_command_output":
		// A local slash command's output already reaches the transcript through
		// the echoed user message (localCommandEcho, FUG-181); the system frame
		// duplicates it.
		return true
	case "files_persisted":
		// Persistence bookkeeping: the file changes already show as tool rows.
		return true
	case "memory_recall":
		// Memory recall is the CLI's own context bookkeeping; nothing to show.
		return true
	case "vcs_state_changed", "control_request_progress", "elicitation_complete",
		"session_state_changed", "worker_shutting_down":
		// FUG-217. A git state hint (the Bash row already shows the command and
		// its cwd is a path), progress of a side question, an MCP elicitation
		// confirmation (the request is answered through its own approval),
		// session idle/running bookkeeping and a bridge-only
		// live-tail signal; none adds anything a row would carry.
		return true
	}
	return false
}

// unhandledSystem maps the system subtypes the transcript already represents
// another way and keeps everything else a notice — never a silent drop (TR-06).
func (n *Normalizer) unhandledSystem(line []byte, env *envelope) Observation {
	if isSilentSystemFrame(env.Subtype) {
		return Observation{}
	}
	if obs, ok := n.mappedSystem(line, env); ok {
		return obs
	}
	return n.unsupported(env, "system/"+env.Subtype)
}

// normalizeAPIRetry maps system/api_retry: the CLI is backing off an API
// error mid-turn. The live activity becomes "retrying" and one notice per
// session counts the retries; only the HTTP status number may reach the
// notice — the vendor's error text never leaves the sealed payload.
func (n *Normalizer) normalizeAPIRetry(line []byte, env *envelope) Observation {
	var w wireAPIRetry
	if json.Unmarshal(line, &w) != nil {
		return n.unsupported(env, "system/api_retry")
	}
	n.setActivityName(activityRetrying)
	text := apiRetryNoticeText
	if w.ErrorStatus != nil && *w.ErrorStatus > 0 {
		text += fmt.Sprintf(" (HTTP %d)", *w.ErrorStatus)
	}
	if n.retry != nil {
		n.retry.count++
		before := *n.retry.item
		next := bumpRevision(n.retry.item)
		next.Content = transcript.NoticeContent{Text: fmt.Sprintf("%s ×%d", text, n.retry.count)}
		*n.retry.item = next
		return Observation{Updates: []Update{{Before: before, After: next}}}
	}
	item := transcript.Item{
		ID:        "notice-" + n.rawRef(env),
		SessionID: n.session,
		TurnID:    n.currentTurnID(),
		Kind:      transcript.Notice,
		RawRef:    n.rawRef(env),
		Metadata:  transcript.NoticeMetadata{Level: noticeLevelWarn, Code: noticeCodeAPIRetry},
		Content:   transcript.NoticeContent{Text: text},
	}
	if item.TurnID != "" {
		stored := item
		n.retry = &unsupportedNotice{item: &stored, count: 1}
	}
	return Observation{Records: []transcript.Item{item}}
}

// normalizeCommandsChanged maps system/commands_changed: the vendor's own
// slash command list changed (a skill or plugin landed). A frame carrying a
// list of names or of command objects refreshes it, with the terminal-only
// commands still hidden (the frame's own list, else the one remembered from
// system/init); a frame without one is bookkeeping and stays silent. Any
// other shape fails the decode and stays a notice.
func (n *Normalizer) normalizeCommandsChanged(line []byte, env *envelope) Observation {
	var w wireCommandsChanged
	if json.Unmarshal(line, &w) != nil {
		return n.unsupported(env, "system/commands_changed")
	}
	list := w.SlashCommands
	if list == nil {
		var ok bool
		if list, ok = n.changedCommands(w.Commands); !ok {
			return n.unsupported(env, "system/commands_changed")
		}
	}
	if list == nil {
		return Observation{}
	}
	// A frame's own terminal list applies to that frame only; the list
	// remembered from system/init stays as it was.
	terminal := n.terminalCommands
	if w.TerminalSlashCommands != nil {
		terminal = w.TerminalSlashCommands
	}
	if n.init == nil {
		n.init = &Init{}
	}
	n.init.SlashCommands = n.describeCommands(list, terminal)
	return Observation{}
}

// normalizeConversationReset maps the top-level conversation_reset frame: the
// CLI cleared or restarted the conversation, so the live activity ends and a
// quiet notice marks the boundary. The turn state machine is untouched — the
// result event still closes the turn the actor opened.
func (n *Normalizer) normalizeConversationReset(env *envelope) Observation {
	n.resetActivity()
	item := transcript.Item{
		ID:        "notice-" + n.rawRef(env),
		SessionID: n.session,
		TurnID:    n.currentTurnID(),
		Kind:      transcript.Notice,
		RawRef:    n.rawRef(env),
		Metadata:  transcript.NoticeMetadata{Level: noticeLevelInfo, Code: noticeCodeConversationReset},
		Content:   transcript.NoticeContent{Text: conversationResetText},
	}
	return Observation{Records: []transcript.Item{item}}
}
