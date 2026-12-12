package claude

// Context compaction and the interrupt echo (vendor-runtime §5.1.1):
// system/compact_boundary becomes a quiet notice(compacted); the synthetic
// user message that follows carries the CLI's own summary and becomes the
// expandable body of that notice, never a user_message. The summary is
// untrusted vendor text: it only travels in the sealed item content, which the
// host redacts and cuts like tool output, and is never logged.

import (
	"encoding/json"
	"fmt"
	"strings"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/transcript"
)

const (
	noticeCodeCompacted = "compacted"
	compactedText       = "Context compacted"
	// statusCompacting is the system/status value the CLI repeats while it
	// compacts; the notice ends as compacted or compact_failed.
	statusCompacting        = "compacting"
	noticeCodeCompactFailed = "compact_failed"
	compactFailedText       = "Compaction did not finish"
	// interruptMarker is the text the CLI writes into the replayed user
	// message after an interrupt; the turn already ends as interrupted.
	interruptMarker = "[Request interrupted by user]"
	// localStdoutOpen and localStdoutClose wrap the output of a local slash
	// command in the echoed user message.
	localStdoutOpen              = "<local-command-stdout>"
	localStdoutClose             = "</local-command-stdout>"
	noticeCodeLocalCommandOutput = "local_command_output"
	// maxSummaryBytes bounds the summary kept in memory; the host cuts the
	// stored and shown text further.
	maxSummaryBytes = 64 * 1024
)

type wireCompactBoundary struct {
	Metadata struct {
		PreTokens int64 `json:"pre_tokens"`
	} `json:"compact_metadata"`
}

// compactedNotice remembers the latest compacted notice so the summary that
// follows can extend it.
type compactedNotice struct {
	item transcript.Item
}

func compactedHeadline(preTokens int64) string {
	if preTokens > 0 {
		return fmt.Sprintf("%s (%d tokens before)", compactedText, preTokens)
	}
	return compactedText
}

func compactedItem(session, turn, rawRef, text string) transcript.Item {
	return transcript.Item{
		ID:        "notice-" + rawRef,
		SessionID: session,
		TurnID:    turn,
		Kind:      transcript.Notice,
		RawRef:    rawRef,
		Metadata:  transcript.NoticeMetadata{Level: noticeLevelInfo, Code: noticeCodeCompacted},
		Content:   transcript.NoticeContent{Text: text},
	}
}

func (n *Normalizer) normalizeCompactBoundary(line []byte, env *envelope) Observation {
	var w wireCompactBoundary
	if json.Unmarshal(line, &w) != nil {
		return n.unsupported(env, "system/compact_boundary")
	}
	headline := compactedHeadline(w.Metadata.PreTokens)
	// The running "compacting" notice becomes the compacted row: same id and
	// turn, one row for one compaction (FUG-242).
	if s := n.status; s != nil && s.status == statusCompacting {
		before := s.item
		next := bumpRevision(&s.item)
		next.Metadata = transcript.NoticeMetadata{Level: noticeLevelInfo, Code: noticeCodeCompacted}
		next.Content = transcript.NoticeContent{Text: headline}
		n.status = nil
		n.compacted = &compactedNotice{item: next}
		return Observation{Updates: []Update{{Before: before, After: next}}}
	}
	item := compactedItem(n.session, n.currentTurnID(), n.rawRef(env), headline)
	n.compacted = &compactedNotice{item: item}
	return Observation{Records: []transcript.Item{item}}
}

// abandonedCompaction ends a compacting notice the stream never finished: the
// row reads "Compaction did not finish" instead of running forever.
func (n *Normalizer) abandonedCompaction() []Update {
	s := n.status
	n.status = nil
	if s == nil || s.status != statusCompacting {
		return nil
	}
	next := bumpRevision(&s.item)
	next.Metadata = transcript.NoticeMetadata{Level: noticeLevelWarn, Code: noticeCodeCompactFailed}
	next.Content = transcript.NoticeContent{Text: compactFailedText}
	return []Update{{Before: s.item, After: next}}
}

// userText returns the text of a user message whose content is a bare string
// or an array holding only text blocks, and whether it has no other block
// (a tool_result among them).
func userText(raw json.RawMessage) (blocks []string, ok bool) {
	var text string
	if json.Unmarshal(raw, &text) == nil {
		return []string{text}, true
	}
	var parts []struct {
		Type string `json:"type"`
		Text string `json:"text"`
	}
	if json.Unmarshal(raw, &parts) != nil {
		return nil, false
	}
	for _, p := range parts {
		if p.Type != "text" {
			return nil, false
		}
		blocks = append(blocks, p.Text)
	}
	return blocks, true
}

// isInterruptEcho matches the replayed interrupt marker by structure: exactly
// one text block equal to the marker and no tool_result.
func isInterruptEcho(raw json.RawMessage) bool {
	var parts []struct {
		Type string `json:"type"`
		Text string `json:"text"`
	}
	if json.Unmarshal(raw, &parts) != nil || len(parts) != 1 {
		return false
	}
	return parts[0].Type == "text" && parts[0].Text == interruptMarker
}

// compactSummary turns the synthetic user message into the notice body: the
// notice of this turn gains the summary, or one is created when none exists.
func (n *Normalizer) compactSummary(env *envelope, w *wireUser) Observation {
	blocks, ok := userText(w.Message.Content)
	if !ok {
		return n.unsupported(env, noticeLabel(env))
	}
	summary := clipSummary(strings.Join(blocks, "\n"))
	turn := n.currentTurnID()
	if c := n.compacted; c != nil && c.item.TurnID == turn {
		before := c.item
		next := bumpRevision(&c.item)
		next.Content = transcript.NoticeContent{Text: noticeHeadline(&before) + "\n\n" + summary}
		c.item = next
		return Observation{Updates: []Update{{Before: before, After: next}}}
	}
	item := compactedItem(n.session, turn, n.rawRef(env), compactedText+"\n\n"+summary)
	n.compacted = &compactedNotice{item: item}
	return Observation{Records: []transcript.Item{item}}
}

// noticeHeadline is the first line of a compacted notice, kept when a later
// summary replaces the rest.
func noticeHeadline(item *transcript.Item) string {
	content, ok := item.Content.(transcript.NoticeContent)
	if !ok {
		return compactedText
	}
	head, _, _ := strings.Cut(content.Text, "\n\n")
	return head
}

func clipSummary(s string) string {
	if len(s) <= maxSummaryBytes {
		return s
	}
	cut := maxSummaryBytes
	for cut > 0 && !utf8.RuneStart(s[cut]) {
		cut--
	}
	return s[:cut]
}

// localCommandOutput matches the echo of a local slash command's output by
// structure: the message content is one bare string that opens with the stdout
// tag and ends with its closing tag. A content array, which is how Fugue sends
// the user's own text, never matches, so user text is never taken for it.
func localCommandOutput(raw json.RawMessage) (string, bool) {
	var text string
	if json.Unmarshal(raw, &text) != nil {
		return "", false
	}
	body, ok := strings.CutPrefix(strings.TrimSpace(text), localStdoutOpen)
	if !ok {
		return "", false
	}
	body, ok = strings.CutSuffix(body, localStdoutClose)
	if !ok {
		return "", false
	}
	return body, true
}

// localCommandEcho maps the echoed output of a local slash command to a quiet
// notice carrying the sanitized output. When the turn already has a compacted
// notice the echo only repeats it ("Compacted"), so it folds into that notice
// and adds no row. Output with nothing left to show is silent.
func (n *Normalizer) localCommandEcho(env *envelope, body string) Observation {
	if c := n.compacted; c != nil && c.item.TurnID == n.currentTurnID() {
		return Observation{}
	}
	text := sanitizeVendorText(body)
	if text == "" {
		return Observation{}
	}
	return n.systemNotice(env, noticeLevelInfo, noticeCodeLocalCommandOutput, text)
}
