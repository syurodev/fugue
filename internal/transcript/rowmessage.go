package transcript

// The text of user and assistant messages inside the row projection (FUG-410): a window carries the bounded
// text of each message next to its annotations, so a client draws a message without reading it. Owner:
// transcript domain. Allowed callers: the projection and application tests.

import "unicode/utf8"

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
	// Truncated is true when Text is cut (by the display view or by MessageTextCap); OmittedBytes is how much
	// of the message it leaves out.
	Truncated    bool
	OmittedBytes uint64
	// TextOmitted is true when the response budget left the text out of an item.
	TextOmitted bool
	// Locked is true when the vault is locked: no text goes out.
	Locked bool
	// Streaming is true while Text is the live delta view of the item.
	Streaming bool
	// Note, ShowMoreLabel and Placeholder are the host's wording; each is empty when it does not apply.
	Note, ShowMoreLabel, Placeholder string
}

// isMessage is true for the two kinds whose text a window carries.
func isMessage(kind Kind) bool { return kind == UserMessage || kind == AssistantMessage }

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
func messageText(item *RowItem) MessageText {
	if item.Locked {
		return MessageText{Locked: true, Placeholder: noteLocked}
	}
	text, cut := capMessageText(item.View.Text)
	message := MessageText{Text: text, Streaming: item.Streaming}
	message.OmittedBytes = cut
	if item.View.OmittedBytes > 0 {
		message.OmittedBytes += uint64(item.View.OmittedBytes)
	}
	if cut > 0 || item.View.Truncated {
		message.Truncated = true
		message.Note, message.ShowMoreLabel = noteCut, labelShowMore
	}
	return message
}

// messageTexts builds the text of every visible message of a window and applies the response budget: the
// newest items are served first, and an item whose text no longer fits carries none and says so. The texts of
// items that carry none still feed the annotations, which stay as small as the cap.
func messageTexts(items []RowItem, specs map[string]RowSpec, budget int) map[string]MessageText {
	out := map[string]MessageText{}
	left := budget
	for i := len(items) - 1; i >= 0; i-- {
		item := &items[i]
		if !isMessage(item.Kind) || specs[item.ID].Hidden {
			continue
		}
		message := messageText(item)
		if len(message.Text) > left {
			message.TextOmitted, message.Placeholder = true, noteLoading
			message.Text, message.Truncated, message.Note, message.ShowMoreLabel = "", false, "", ""
		}
		left -= len(message.Text)
		out[item.ID] = message
	}
	return out
}
