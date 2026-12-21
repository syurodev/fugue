package transcript

import (
	"regexp"
	"strings"

	"github.com/syurodev/fugue/internal/urlpolicy"
)

// The quiet rows: each kind that is not a tool reads through one small, typed summary the host builds, so
// a client never parses notice text.

// HookSummary is one vendor hook run as a quiet row (transcript TR-06).
type HookSummary struct {
	Name, Event, Outcome string
	// ExitCode is empty when the hook reported none.
	ExitCode string
	// Mark is the glyph after the name and MarkLabel its spoken form.
	Mark, MarkLabel string
	// Failure is what a failed hook adds after its name; empty otherwise.
	Failure string
	// Detail is what the opened row says before the output.
	Detail string
	Output string
	// Title is the heading of the line: the hook's name.
	Title string
}

// HookOutcome values.
const (
	hookOK      = "ok"
	hookFailed  = "failed"
	hookUnknown = "unknown"
)

// SummarizeHook reads a hook notice. The host's level is the verdict on failure; a hook that never
// answered is unknown, not a success.
func SummarizeHook(item *RowItem) HookSummary {
	hook := item.View.Hook
	var event, outcomeText, exitCode, name string
	if hook != nil {
		event, outcomeText, name = hook.Event, hook.Outcome, strings.TrimSpace(hook.Name)
		if hook.Answered {
			exitCode = itoa(int64(hook.ExitCode))
		}
	}
	outcome := hookOK
	switch {
	case item.Meta.Level == levelErrorWord:
		outcome = hookFailed
	case hook != nil && !hook.Answered:
		outcome = hookUnknown
	}
	summary := HookSummary{
		Name:     spaceSeparators(first(name, event, codeHook)),
		Event:    event,
		Outcome:  outcome,
		ExitCode: exitCode,
		Output:   item.View.Text,
	}
	switch outcome {
	case hookFailed:
		summary.Mark, summary.MarkLabel = "✗", statusFailed
		summary.Failure = hookFailure(exitCode, outcomeText)
	case hookUnknown:
		summary.Mark, summary.MarkLabel = "?", "no result"
	default:
		summary.Mark, summary.MarkLabel = "✓", statusSucceeded
	}
	parts := []string{event, outcomeText}
	if exitCode != "" {
		parts = append(parts, "exit "+exitCode)
	}
	summary.Detail = joinNonEmpty(parts, " · ")
	summary.Title = summary.Name
	return summary
}

// spaceSeparators writes "SessionStart:startup" as "SessionStart · startup".
func spaceSeparators(name string) string {
	parts := strings.Split(name, ":")
	for i := range parts {
		parts[i] = strings.TrimSpace(parts[i])
	}
	return strings.Join(parts, " · ")
}

func hookFailure(exitCode, outcome string) string {
	if exitCode != "" && exitCode != "0" {
		return "exit " + exitCode
	}
	return first(outcome, statusFailed)
}

func joinNonEmpty(parts []string, separator string) string {
	kept := make([]string, 0, len(parts))
	for _, part := range parts {
		if part != "" {
			kept = append(kept, part)
		}
	}
	return strings.Join(kept, separator)
}

// Compaction phases (FUG-242): one compaction is one row the host revises.
const (
	compactionRunning = "running"
	compactionDone    = "done"
	compactionFailed  = "failed"
)

// compactionPhase is empty for an item that is not a compaction notice.
func compactionPhase(item *RowItem) string {
	if item.Kind != Notice {
		return ""
	}
	switch item.Meta.Code {
	case codeCompacted:
		return compactionDone
	case codeCompactFailed:
		return compactionFailed
	case "status":
		if strings.TrimSpace(item.View.Text) == "compacting" {
			return compactionRunning
		}
	}
	return ""
}

// CompactedSummary is a context compaction as a quiet row. The body is the CLI's own summary of the
// earlier conversation: untrusted vendor text, drawn as plain text. The time a running compaction has
// taken depends on the client's clock and stays with the client, which ticks it from the two stamps.
type CompactedSummary struct {
	Phase, Title, Body string
	// Label is the wording of the line in its phase.
	Label string
	// StartedUnixMillis is when the compaction began (the item's created time) and UpdatedUnixMillis its last
	// update; zero when unknown. A client times a running compaction as max(now, updated) - started.
	StartedUnixMillis, UpdatedUnixMillis int64
}

// compactedLabel words the line of a compaction: the running text while it runs, the CLI's own headline when
// it is done, and its failure text (or a fixed one) when it failed.
func compactedLabel(phase, title, head string) string {
	switch phase {
	case compactionRunning:
		return labelCompacting
	case compactionFailed:
		return first(head, labelCompactFailed)
	}
	return title
}

func tokensBefore(headline string) string {
	const open, tail = "(", " tokens before)"
	at := strings.LastIndex(headline, open)
	end := strings.Index(headline[max(at, 0):], tail)
	if at < 0 || end < 0 {
		return headline
	}
	digits := headline[at+1 : at+end]
	count, ok := parseCount(digits)
	if !ok {
		return headline
	}
	return headline[:at] + "(" + FormatTokenCount(count) + tail + headline[at+end+len(tail):]
}

func parseCount(digits string) (int64, bool) {
	if digits == "" {
		return 0, false
	}
	var count int64
	for _, r := range digits {
		if r < '0' || r > '9' {
			return 0, false
		}
		count = count*10 + int64(r-'0')
	}
	return count, true
}

func summarizeCompacted(item *RowItem, phase string) CompactedSummary {
	head, body, found := strings.Cut(item.View.Text, "\n\n")
	title := tokensBefore(first(head, "Context compacted"))
	if !found {
		body = ""
	}
	summary := CompactedSummary{Phase: phase, Title: title, Body: strings.TrimSpace(body), Label: compactedLabel(phase, title, head)}
	if !item.CreatedAt.IsZero() {
		summary.StartedUnixMillis = item.CreatedAt.UnixMilli()
	}
	if !item.UpdatedAt.IsZero() {
		summary.UpdatedUnixMillis = max(item.UpdatedAt.UnixMilli(), summary.StartedUnixMillis)
	}
	return summary
}

// VendorExitSummary is a vendor process that ended by itself.
type VendorExitSummary struct {
	Title, Tail string
	// Locked is true when the vault was locked: the code and the tail are hidden.
	Locked bool
	// LockedLabel is the pill of a locked row.
	LockedLabel string
}

func vendorName(vendor string) string {
	switch vendor {
	case "claude":
		return "Claude"
	case "codex":
		return "Codex"
	case "agy":
		return "Antigravity"
	}
	return "The vendor"
}

// legacyExit matches the fixed sentence an older row carries without the typed exit code.
var legacyExit = regexp.MustCompile(`^The vendor process exited by itself with exit code (-?\d+)\.`)

func summarizeVendorExit(item *RowItem, vendor string) VendorExitSummary {
	name := vendorName(vendor)
	if item.Locked {
		return VendorExitSummary{Title: name + " exited", Locked: true, LockedLabel: labelLocked}
	}
	lead, tail, _ := strings.Cut(item.View.Text, "\n\n")
	summary := VendorExitSummary{Title: name + " exited", Tail: strings.TrimSpace(tail)}
	switch match := legacyExit.FindStringSubmatch(lead); {
	case item.View.ExitCode != nil:
		summary.Title += " (code " + itoa(int64(*item.View.ExitCode)) + ")"
	case match != nil:
		summary.Title += " (code " + match[1] + ")"
	}
	return summary
}

// CodeChangeSummary is a published code change. The link is the vendor's address, untrusted: the client
// opens it only when it is a public https URL, and re-checks at the click.
type CodeChangeSummary struct {
	Text, Link string
	// OpenLabel is the pill of a row whose link may be opened.
	OpenLabel string
}

func summarizeCodeChange(item *RowItem) CodeChangeSummary {
	if item.Locked {
		return CodeChangeSummary{Text: "Code change published"}
	}
	link := item.View.Link
	if !urlpolicy.IsPublicHTTPSURL(link) {
		link = ""
	}
	summary := CodeChangeSummary{Text: first(item.View.Text, "Code change published"), Link: link}
	if link != "" {
		summary.OpenLabel = labelOpen
	}
	return summary
}

// TurnDiffSummary is a turn's file diff as a quiet row (git-guard §3.2): counts and paths, no diff text.
type TurnDiffSummary struct {
	Label        string
	ChangedFiles int64
	Files        []FileSummary
	Partial      bool
	Overlapped   bool
	// PartialLabel and OverlappedLabel are the pills of the two flags; FilesNote is shown under the list of a
	// partial diff.
	PartialLabel, OverlappedLabel, FilesNote string
}

func turnDiffChangedFiles(meta *RowMeta) int64 {
	return meta.FilesAdded + meta.FilesModified + meta.FilesDeleted + meta.FilesRenamed
}

func summarizeTurnDiff(item *RowItem) TurnDiffSummary {
	count := turnDiffChangedFiles(&item.Meta)
	noun := "files"
	if count == 1 {
		noun = "file"
	}
	summary := TurnDiffSummary{
		Label: "Turn diff · " + itoa(count) + " " + noun, ChangedFiles: count, Files: item.View.Files,
		Partial: item.Meta.Status == "partial", Overlapped: item.Meta.Overlapped,
	}
	if summary.Partial {
		summary.PartialLabel, summary.FilesNote = labelPartial, noteFilesShort
	}
	if summary.Overlapped {
		summary.OverlappedLabel = labelOverlapped
	}
	return summary
}

// ReasoningRedacted is the ReasoningState of a thought the vendor hid: it carries no text anywhere.
const ReasoningRedacted = "redacted"

// ReasoningSummary is the quiet line of a thought.
type ReasoningSummary struct {
	Label    string
	Opens    bool
	Redacted bool
	// OpenByDefault is true while the thought streams: a thought in progress is open, a finished one is closed.
	OpenByDefault bool
}

func summarizeReasoning(item *RowItem) ReasoningSummary {
	redacted := item.Meta.ReasoningState == ReasoningRedacted
	label := "Thought"
	switch {
	case item.Streaming:
		label = "Thinking…"
	case item.Meta.DurationMillis > 0:
		label = "Thought for " + FormatDuration(item.Meta.DurationMillis)
	}
	if redacted {
		label += " (hidden by the vendor)"
	}
	return ReasoningSummary{
		Label: label, Opens: item.View.Text != "" && !redacted, Redacted: redacted,
		OpenByDefault: item.Streaming && !redacted,
	}
}

// IsEmptyReasoning is a finished thought with nothing to show: Claude sends a signed block without text.
// It draws nothing and breaks nothing.
func IsEmptyReasoning(item *RowItem) bool {
	return item.Kind == Reasoning && !item.Streaming && item.View.Text == "" &&
		item.Meta.ReasoningState != ReasoningRedacted && item.Meta.DurationMillis <= 0
}

// isInvisible is an item that draws nothing: token usage, the quota windows of a rate-limit frame and the
// turn_diff of a turn that changed no files. Like an empty thought they must not close a group.
func isInvisible(item *RowItem) bool {
	switch string(item.Kind) {
	case string(Usage), string(Quota):
		return true
	case string(TurnDiff):
		return turnDiffChangedFiles(&item.Meta) == 0
	}
	return false
}

// Subagent phases (FUG-238).
const (
	PhaseRunning    = "running"
	PhaseBackground = "background"
	PhaseFinished   = "finished"
	PhaseFailed     = "failed"
	PhaseStopped    = "stopped"
	PhaseEnded      = "ended"
)

// SubagentPhase is the phase of a subagent item, or empty for any other item. A background run stays
// "background" until the vendor reports its end.
func SubagentPhase(item *RowItem) string {
	if item.Kind != Subagent {
		return ""
	}
	switch item.Meta.Status {
	case statusSucceeded:
		return PhaseFinished
	case statusFailed:
		return PhaseFailed
	case "cancelled":
		return PhaseStopped
	case statusPending, statusRunning:
		if item.Meta.Background {
			return PhaseBackground
		}
		return PhaseRunning
	}
	return PhaseEnded
}

// subagentHeadline is the first words of a subagent row's status line, by phase.
func subagentHeadline(phase string) string {
	switch phase {
	case PhaseBackground:
		return textInBackground
	case PhaseFinished:
		return "Finished"
	case PhaseFailed:
		return "Failed"
	case PhaseStopped:
		return "Stopped"
	}
	return "Ended"
}

// subagentStatusLine is the right-hand text of a subagent row: "In background · 12 steps · 3m 2s · Bash".
// A foreground run that has not ended returns false: it keeps the plain "running…" and the step badge.
func subagentStatusLine(item *RowItem) (string, bool, bool) {
	phase := SubagentPhase(item)
	if phase == "" || phase == PhaseRunning {
		return "", false, false
	}
	parts := []string{subagentHeadline(phase)}
	if item.Meta.StepCount > 0 {
		parts = append(parts, plural(item.Meta.StepCount, "step", "steps"))
	}
	if item.Meta.DurationMillis > 0 {
		parts = append(parts, FormatDuration(item.Meta.DurationMillis))
	}
	if phase == PhaseBackground && item.Meta.Tool != "" {
		parts = append(parts, item.Meta.Tool)
	}
	return strings.Join(parts, " · "), phase == PhaseFailed, true
}

// fillDetail fills the typed summary of an item that reads as a quiet row. The vendor names the session's
// vendor process for the exit notice.
func (s *RowSpec) fillDetail(item *RowItem, vendor string) {
	switch string(item.Kind) {
	case string(Plan):
		summary := summarizePlan(item)
		s.Detail.Plan = &summary
	case string(Reasoning):
		summary := summarizeReasoning(item)
		s.Detail.Reasoning = &summary
		s.Opens = summary.Opens
	case string(TurnDiff):
		summary := summarizeTurnDiff(item)
		s.Detail.TurnDiff = &summary
	case string(Notice):
		s.fillNoticeDetail(item, vendor)
	}
}

func (s *RowSpec) fillNoticeDetail(item *RowItem, vendor string) {
	switch item.Meta.Code {
	case codeHook:
		summary := SummarizeHook(item)
		s.Detail.Hook = &summary
		s.Opens = strings.TrimSpace(summary.Output) != ""
	case "vendor_exit":
		summary := summarizeVendorExit(item, vendor)
		s.Detail.VendorExit = &summary
	case codeChangeDone:
		summary := summarizeCodeChange(item)
		s.Detail.CodeChange = &summary
	default:
		if phase := compactionPhase(item); phase != "" {
			summary := summarizeCompacted(item, phase)
			s.Detail.Compacted = &summary
			return
		}
		summary := summarizeNotice(item)
		s.Detail.Notice = &summary
	}
}
