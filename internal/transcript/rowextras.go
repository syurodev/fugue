package transcript

// The plan, the notice, the origin of a message and the chips of a row (FUG-550): rules the frozen Electron
// renderer held on the client, now decided by the host so a client only draws. Owner: transcript domain.
// Allowed callers: the projection and application tests.

import (
	"regexp"
	"strings"
	"unicode"
	"unicode/utf8"
)

// Bounds of the text a row carries, in bytes: one plan step, one notice, and the digits of a repeat count.
const (
	PlanStepTextCap = 1 << 10
	NoticeTextCap   = 4 << 10
	countDigitsCap  = 9
)

// PlanStepCap bounds the steps one plan row carries; the rest is counted in PlanSummary.Omitted.
const PlanStepCap = 100

// Plan step states.
const (
	StepPending    = "pending"
	StepInProgress = "in_progress"
	StepCompleted  = "completed"
)

// Notice levels as a row draws them.
const (
	NoticeInfo    = "info"
	NoticeWarning = "warning"
	NoticeDanger  = "danger"
)

// Chip kinds.
const (
	ChipWorker     = "worker"
	ChipQuotaHeavy = "quota_heavy"
)

const (
	levelErrorWord    = "error"
	codeChangeDone    = "code_change_published"
	stepLabelDone     = "done"
	codeCompacted     = "compacted"
	codeCompactFailed = "compact_failed"
	codeUnsupported   = "unsupported_event"
	codeAnswerUnacked = "answer_unacknowledged"
	labelPlan         = "Plan"
	labelStop         = "Stop"
	labelQuotaHeavy   = "Quota heavy"
	tipQuotaHeavy     = "This command runs several model calls in one session and can use a lot of your agy quota."
	labelNotice       = "Notice"
	labelUnsupported  = "Unsupported event: "
	originLead        = "lead"
	originFugue       = "fugue"
	labelOriginLead   = "From lead"
	labelOriginFugue  = "Fugue"
	vendorAgy         = "agy"
	workerLabelPrefix = "agy worker "
	workerIDLength    = 36
	workerShortLength = 8
	nestedLabelOne    = "1 nested action"
	nestedLabelMany   = " nested actions"
)

// PlanStep is one step of a plan row.
type PlanStep struct {
	Text string
	// State is pending, in_progress or completed; StateLabel is its wording ("pending", "in progress", "done").
	State, StateLabel string
}

// PlanSummary is a plan as a row: its steps in the vendor's order. Step text is content: a locked item carries
// none and says so.
type PlanSummary struct {
	Title string
	Steps []PlanStep
	// Omitted is how many steps the cap left out; Note says so and is empty otherwise.
	Omitted int64
	Note    string
	// Locked is true when the vault is locked: no step text goes out. LockedLabel is the pill of a locked row.
	Locked      bool
	LockedLabel string
}

// stripStepPrefix splits the vendor's own state prefix off a step; ok is false when it has none.
func stripStepPrefix(label string) (rest, state string, ok bool) {
	switch {
	case strings.HasPrefix(label, "[completed] "):
		return label[len("[completed] "):], StepCompleted, true
	case strings.HasPrefix(label, "[done] "):
		return label[len("[done] "):], StepCompleted, true
	case strings.HasPrefix(label, "[in_progress] "):
		return label[len("[in_progress] "):], StepInProgress, true
	case strings.HasPrefix(label, "[pending] "):
		return label[len("[pending] "):], StepPending, true
	}
	return label, "", false
}

func stepStateLabel(state string) string {
	switch state {
	case StepCompleted:
		return stepLabelDone
	case StepInProgress:
		return "in progress"
	}
	return StepPending
}

// parsePlanStep reads one stored step: the vendor's own prefix wins, else its place against the current step
// (1-based; 0 is none, so every step is pending).
func parsePlanStep(raw string, index1, current int64) PlanStep {
	label := strings.TrimSpace(raw)
	state := StepPending
	rest, prefixed, matched := stripStepPrefix(label)
	if matched {
		label, state = strings.TrimSpace(rest), prefixed
	}
	if !matched && current > 0 {
		switch {
		case index1 < current:
			state = StepCompleted
		case index1 == current:
			state = StepInProgress
		}
	}
	return PlanStep{Text: capText(label, PlanStepTextCap), State: state, StateLabel: stepStateLabel(state)}
}

// planRawSteps is the stored list of the plan: the view's steps, else the lines of its text.
func planRawSteps(item *RowItem) []string {
	if len(item.View.Steps) > 0 {
		return item.View.Steps
	}
	text := strings.TrimSpace(item.View.Text)
	if text == "" {
		return nil
	}
	return strings.Split(text, "\n")
}

func summarizePlan(item *RowItem) PlanSummary {
	summary := PlanSummary{Title: labelPlan}
	if item.Locked {
		summary.Locked, summary.LockedLabel = true, labelLocked
		return summary
	}
	raw := planRawSteps(item)
	for i, step := range raw {
		if i >= PlanStepCap {
			break
		}
		summary.Steps = append(summary.Steps, parsePlanStep(step, int64(i+1), item.Meta.CurrentStep))
	}
	if omitted := len(raw) - len(summary.Steps); omitted > 0 {
		summary.Omitted = int64(omitted)
		summary.Note = "Showing the first " + itoa(PlanStepCap) + " of " + itoa(int64(len(raw))) + " steps."
	}
	return summary
}

// NoticeSummary is a host or vendor notice as a row. Text is content: a locked item carries none.
type NoticeSummary struct {
	// Level is info, warning or danger.
	Level string
	Text  string
	// Count is how many times an unsupported event repeated (the "×N" of its text); 0 when it did not.
	Count int64
	// CountLabel is the pill of Count ("×3"); empty when Count is 0.
	CountLabel string
	// Stop is true when the row carries a Stop control that interrupts the turn; StopLabel is its wording.
	Stop      bool
	StopLabel string
	Locked    bool
	// LockedLabel is the pill of a locked row.
	LockedLabel string
}

var unsupportedCount = regexp.MustCompile(`^(.*)\s×(\d+)$`)

func noticeLevel(item *RowItem) string {
	if item.Meta.Code == codeAnswerUnacked {
		return NoticeWarning
	}
	switch item.Meta.Level {
	case levelErrorWord:
		return NoticeDanger
	case "warning":
		return NoticeWarning
	}
	return NoticeInfo
}

func summarizeNotice(item *RowItem) NoticeSummary {
	summary := NoticeSummary{Level: noticeLevel(item)}
	if item.Meta.Code == codeAnswerUnacked {
		summary.Stop, summary.StopLabel = true, labelStop
	}
	if item.Locked {
		summary.Locked, summary.LockedLabel = true, labelLocked
		return summary
	}
	text := strings.TrimSpace(item.View.Text)
	summary.Text = capText(first(text, item.Meta.Code, labelNotice), NoticeTextCap)
	if item.Meta.Code != codeUnsupported || text == "" {
		return summary
	}
	event := text
	if match := unsupportedCount.FindStringSubmatch(text); match != nil {
		if count, ok := parseCount(match[2]); ok && count > 0 && len(match[2]) <= countDigitsCap {
			event, summary.Count, summary.CountLabel = match[1], count, "×"+itoa(count)
		}
	}
	summary.Text = capText(labelUnsupported+strings.TrimSpace(event), NoticeTextCap)
	return summary
}

// originLabel is the header of a user message that did not come from the user: the message's own origin, else
// its turn's.
func originLabel(item *RowItem) string {
	if item.Kind != UserMessage {
		return ""
	}
	switch first(item.Meta.Origin, item.TurnOrigin) {
	case originLead:
		return labelOriginLead
	case originFugue:
		return labelOriginFugue
	}
	return ""
}

// RowChip is a small read-only tag on a row: the kind says which, the label and tooltip are the host's words.
type RowChip struct {
	Kind, Label, Tooltip string
}

// workerID is a canonical UUID. The id began as untrusted vendor wire data, so anything else gets no label.
var workerID = regexp.MustCompile(`^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$`)

func isWorkerID(id string) bool { return workerID.MatchString(id) }

func rowChips(item *RowItem, options *ProjectOptions) []RowChip {
	var chips []RowChip
	if id := item.Meta.WorkerID; item.Kind == ToolCall && isWorkerID(id) {
		id = strings.ToLower(id)
		chips = append(chips, RowChip{Kind: ChipWorker, Label: workerLabelPrefix + id[:workerShortLength], Tooltip: workerLabelPrefix + id})
	}
	if item.Kind == UserMessage && !item.Locked && multiAgentCommand(options.MultiAgentCommands, item.View.Text) {
		chips = append(chips, RowChip{Kind: ChipQuotaHeavy, Label: labelQuotaHeavy, Tooltip: tipQuotaHeavy})
	}
	return chips
}

// capText cuts text to limit bytes at a character boundary and marks the cut with an ellipsis.
func capText(text string, limit int) string {
	if len(text) <= limit {
		return text
	}
	cut := limit
	for cut > 0 && !utf8.RuneStart(text[cut]) {
		cut--
	}
	return text[:cut] + "…"
}

// multiAgentCommand reports whether the first word of the prompt is `/` and exactly one of the names: the
// vendor reads a command only there, and the same word later in the prompt is plain text.
func multiAgentCommand(names []string, text string) bool {
	word := strings.TrimLeftFunc(text, isSpaceRune)
	if end := strings.IndexFunc(word, isSpaceRune); end >= 0 {
		word = word[:end]
	}
	name, ok := strings.CutPrefix(word, "/")
	if !ok {
		return false
	}
	for _, candidate := range names {
		if candidate == name {
			return true
		}
	}
	return false
}

func isSpaceRune(r rune) bool { return unicode.IsSpace(r) }

// nestedLabel words the collapsible line of the actions nested under a subagent.
func nestedLabel(count int) string {
	if count == 1 {
		return nestedLabelOne
	}
	return itoa(int64(count)) + nestedLabelMany
}

// openNested is true while the subagent works in the foreground or is queued, or streams: a run that waits for
// the user keeps its nested actions closed.
func openNested(item *RowItem) bool {
	return item.Meta.Status == statusRunning || item.Meta.Status == statusPending || item.Streaming
}
