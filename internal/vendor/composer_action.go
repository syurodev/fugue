package vendor

import (
	"fmt"
	"strings"
)

// What Enter does in a session's composer (FUG-414). The host decides, so every
// client draws the same answer and none keeps its own list of states.

// EnterAction is what Enter does with the typed text.
type EnterAction string

// The four actions.
const (
	EnterSend    EnterAction = "send"
	EnterSteer   EnterAction = "steer"
	EnterQueue   EnterAction = "queue"
	EnterBlocked EnterAction = "blocked"
)

// MaxQueuedPrompts is the most prompts the host holds for one session while a
// turn runs; it is the same limit the Electron client kept.
const MaxQueuedPrompts = 10

// queuePreviewRunes is the longest preview of a queued prompt.
const queuePreviewRunes = 160

// Fixed sentences of a blocked composer. They carry nothing a vendor sent.
const (
	blockedApproval = "Waiting for your approval. Answer it in the Inbox, then send."
	blockedStarting = "The session is starting. Send once it is ready."
	blockedVault    = "The vault is locked. Unlock it to continue."
	blockedQuota    = "The session waits for the vendor's quota to reset."
	blockedCapacity = "The session waits for the vendor to have capacity."
	blockedWaiting  = "The session is waiting. Try again in a moment."
)

// ComposerFacts are the inputs of the Enter rule.
type ComposerFacts struct {
	State         string
	WaitingReason string
	// Steer is the vendor's capability.steer.
	Steer bool
	// Stopped, SendResumes and LockedText are the stopped-session rules.
	Stopped     bool
	SendResumes bool
	LockedText  string
	// Queued is how many prompts the host holds for the session.
	Queued int
}

// EnterDecision is the action and, for a blocked composer, the reason.
type EnterDecision struct {
	Action EnterAction
	Reason string
}

// DecideEnter applies the rule. A stopped session sends (which resumes it) when
// it may resume and is locked otherwise. While a turn runs, a vendor that can
// steer takes the text into the turn; one that cannot has it queued, and a full
// queue blocks. A steer during an approval would fail (the turn is not
// running), so a steering vendor is blocked there; a queued prompt waits behind
// the approval like behind the turn.
func DecideEnter(f *ComposerFacts) EnterDecision {
	if f.Stopped {
		if f.SendResumes {
			return EnterDecision{Action: EnterSend}
		}
		return EnterDecision{Action: EnterBlocked, Reason: f.LockedText}
	}
	switch SessionState(f.State) {
	case StateReady:
		return EnterDecision{Action: EnterSend}
	case StateRunning:
		if f.Steer {
			return EnterDecision{Action: EnterSteer}
		}
		return queueOrBlock(f.Queued)
	case StateAwaitingApproval:
		if f.Steer {
			return EnterDecision{Action: EnterBlocked, Reason: blockedApproval}
		}
		return queueOrBlock(f.Queued)
	case StateStarting:
		return EnterDecision{Action: EnterBlocked, Reason: blockedStarting}
	case StateWaiting:
		return EnterDecision{Action: EnterBlocked, Reason: waitingText(WaitingReason(f.WaitingReason))}
	case StateDetached, StateClosed:
		// A stopped session is decided above through Stopped; one that is not
		// flagged stopped yet falls to the generic wait line.
	}
	return EnterDecision{Action: EnterBlocked, Reason: blockedWaiting}
}

func queueOrBlock(queued int) EnterDecision {
	if queued >= MaxQueuedPrompts {
		return EnterDecision{Action: EnterBlocked, Reason: fmt.Sprintf("You can queue at most %d messages while a turn is running.", MaxQueuedPrompts)}
	}
	return EnterDecision{Action: EnterQueue}
}

func waitingText(reason WaitingReason) string {
	switch reason {
	case WaitingVaultLocked:
		return blockedVault
	case WaitingQuota:
		return blockedQuota
	case WaitingCapacity:
		return blockedCapacity
	}
	return blockedWaiting
}

// QueuePreview is the one-line label of a queued prompt: whitespace collapsed,
// control, bidi and zero-width characters dropped, cut at 160 characters, or the
// attachment count when there is no text.
func QueuePreview(text string, attachments int) string {
	words := strings.Fields(text)
	for i, w := range words {
		words[i] = strings.Map(func(r rune) rune {
			if isInvisibleRune(r) {
				return -1
			}
			return r
		}, w)
	}
	collapsed := strings.Join(strings.Fields(strings.Join(words, " ")), " ")
	if collapsed == "" {
		if attachments == 1 {
			return "[1 attachment]"
		}
		return fmt.Sprintf("[%d attachments]", attachments)
	}
	runes := []rune(collapsed)
	if len(runes) > queuePreviewRunes {
		return string(runes[:queuePreviewRunes-1]) + "…"
	}
	return collapsed
}
