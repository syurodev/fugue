package transcript

// The text of user and assistant messages and of thoughts inside the row projection (FUG-410, FUG-546): a
// window carries the bounded text of each of them next to its annotations, so a client draws a row without
// reading the item. Owner:
// transcript domain. Allowed callers: the projection and application tests.

import (
	"strings"
	"time"
	"unicode/utf8"
)

const (
	// MessageTextCap bounds the text of one message in a window: its first 64 KiB. The host's display view
	// already cuts at the same size; the cap holds for any view that is longer (a live delta).
	MessageTextCap = 64 << 10
	// MessageTextBudget bounds the text of one response: 8 MiB, far under the 32 MiB message cap of a client.
	MessageTextBudget = 8 << 20
)

// MessageText is the text of one message at the revision of its item, and the wording around it.
type MessageText struct {
	Text string
	// Truncated is true when the text is cut (by the display view or by MessageTextCap); OmittedBytes is how much
	// of the message the cut leaves out. Both keep describing that cut when TextDeferred leaves the text itself out.
	Truncated    bool
	OmittedBytes uint64
	// TextDeferred is true when the response budget left the text out of an item: the client reads it later.
	TextDeferred bool
	// Locked is true when the vault is locked: no text goes out.
	Locked bool
	// Streaming is true while Text is the live delta view of the item.
	Streaming bool
	// Note and ShowMoreLabel are the host's wording of a cut text; Placeholder is what a row says while its text
	// is not here (loading, or locked). Each is empty when it does not apply.
	Note, ShowMoreLabel, Placeholder string
	// TimeLabel is the clock time of the message ("14:32", 24-hour) and TimeFull its date and time for a tooltip
	// ("Dec 6, 2026, 14:32", 24-hour), both in the zone of the projection; empty when the item has no known time.
	TimeLabel, TimeFull string
	// CopyLabel and CopiedLabel are the wording of the copy-markdown action and of its confirmation; empty on a
	// message with no text to copy: locked, streaming or empty (a deferred text is fetched later and stays copyable).
	CopyLabel, CopiedLabel string
}

const (
	timeLabelLayout = "15:04"
	timeFullLayout  = "Jan 2, 2006, 15:04"
)

// messageTimes words the time of a message in zone (UTC when nil); both are empty for an unknown time.
func messageTimes(created time.Time, zone *time.Location) (label, full string) {
	if created.IsZero() {
		return "", ""
	}
	if zone == nil {
		zone = time.UTC
	}
	local := created.In(zone)
	return local.Format(timeLabelLayout), local.Format(timeFullLayout)
}

// isMessage is true for the two kinds whose text a window carries.
func isMessage(kind Kind) bool { return kind == UserMessage || kind == AssistantMessage }

// hasRowText is true for every kind whose text a window carries: the two message kinds and a thought.
func hasRowText(kind Kind) bool { return isMessage(kind) || kind == Reasoning }

// reasoningText is the text a window carries for a thought: the message text without the time and the copy
// wording, which belong to user and assistant messages only. A redacted thought carries no text and no
// placeholder; a locked one carries the placeholder and no text, like a message.
func reasoningText(item *RowItem, zone *time.Location) MessageText {
	if item.Meta.ReasoningState == ReasoningRedacted && !item.Locked {
		return MessageText{}
	}
	text := messageText(item, zone)
	text.TimeLabel, text.TimeFull, text.CopyLabel, text.CopiedLabel = "", "", "", ""
	return text
}

// capMessageText cuts text to MessageTextCap at a character boundary.
func capMessageText(text string) (string, uint64) {
	if len(text) <= MessageTextCap {
		return text, 0
	}
	cut := MessageTextCap
	for cut > 0 && !utf8.RuneStart(text[cut]) {
		cut--
	}
	return text[:cut], uint64(max(len(text)-cut, 0))
}

// messageText is the text a window carries for one message, before the response budget. It never carries
// text of a locked item.
func messageText(item *RowItem, zone *time.Location) MessageText {
	label, full := messageTimes(item.CreatedAt, zone)
	if item.Locked {
		return MessageText{Locked: true, Placeholder: noteLocked, TimeLabel: label, TimeFull: full}
	}
	text, cut := capMessageText(item.View.Text)
	message := MessageText{
		Text: text, Streaming: item.Streaming, Placeholder: noteLoading,
		TimeLabel: label, TimeFull: full, CopyLabel: labelCopyMarkdown, CopiedLabel: labelCopied,
	}
	message.OmittedBytes = cut
	if item.View.OmittedBytes > 0 {
		message.OmittedBytes += uint64(item.View.OmittedBytes)
	}
	if item.Streaming || text == "" {
		message.CopyLabel, message.CopiedLabel = "", ""
	}
	if cut > 0 || item.View.Truncated {
		message.Truncated = true
		message.Note, message.ShowMoreLabel = noteCut, labelShowMore
	}
	return message
}

// messageTexts builds the text of every visible message and thought of a window and applies the response
// budget. Messages are served first and thoughts get what is left; inside each class the newest items are
// served first, and at the first item whose text no longer fits, that item and every older one of the class
// carry none and say so (so the oldest items lose their text, never a middle one). The cut wording stays on
// them. The texts of those items still feed the annotations, which stay as small as the cap.
func messageTexts(items []RowItem, specs map[string]RowSpec, budget int, zone *time.Location) map[string]MessageText {
	out := map[string]MessageText{}
	// Messages take the budget first and thoughts only what is left, so a thought never starves a message of
	// the same window; inside each class the newest item is served first.
	left := textClass(items, specs, budget, zone, false, out)
	textClass(items, specs, left, zone, true, out)
	return out
}

// textClass serves the texts of the messages (thoughts false) or of the thoughts (thoughts true) newest first
// into out, defers what the budget cannot hold, and returns the budget left.
func textClass(items []RowItem, specs map[string]RowSpec, budget int, zone *time.Location, thoughts bool, out map[string]MessageText) int {
	left, spent := budget, false
	for i := len(items) - 1; i >= 0; i-- {
		item := &items[i]
		if !hasRowText(item.Kind) || (item.Kind == Reasoning) != thoughts || specs[item.ID].Hidden {
			continue
		}
		message := messageText(item, zone)
		if thoughts {
			message = reasoningText(item, zone)
			if message.Text == "" { // redacted or locked: nothing to budget
				out[item.ID] = message
				continue
			}
		}
		if spent || len(message.Text) > left {
			spent = true
			message.TextDeferred, message.Text = true, ""
		}
		left -= len(message.Text)
		out[item.ID] = message
	}
	return left
}

// trimPartialTail drops the last word of a cut text, which may be the start of a link the cut broke.
func trimPartialTail(text string) string {
	if at := strings.LastIndexAny(text, " \t\n"); at >= 0 {
		return text[:at]
	}
	return ""
}

// messageAnnotations reads the bounded text of a message; nil for every other item. A link the cut broke is
// not a link: the last word of a cut text is not read, and the annotations say they are cut.
func messageAnnotations(item *RowItem) *TextAnnotations {
	if !isMessage(item.Kind) {
		return nil
	}
	text, cut := capMessageText(item.View.Text)
	truncated := cut > 0 || item.View.Truncated
	if truncated {
		text = trimPartialTail(text)
	}
	annotations := annotateMessage(item, text)
	if annotations != nil && truncated {
		annotations.Truncated = true
	}
	return annotations
}
