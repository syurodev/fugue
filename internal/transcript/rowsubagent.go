package transcript

import (
	"regexp"
	"sort"
	"strings"
	"time"
	"unicode"
)

// The subagent view (FUG-238, FUG-254): the runs of a session, the step each one is on, the header summary
// and the Transcript view of one run through the same projection as the lead's.

// SubagentRun is one subagent item with its nested items.
type SubagentRun struct {
	ID, TaskID, Title, Prompt, Output, Phase string
	StatusLine                               string
	// PhaseLabel is the host's name of Phase for the status badge.
	PhaseLabel string
	// Model is the display name of the model the run's own frames named, empty while none did; AgentLabel
	// is the vendor's name with it, set by the host, which knows the session's vendor.
	Model, AgentLabel         string
	Danger, Background        bool
	StepCount, DurationMillis int64
	ActiveTool                string
	// RunningSteps are the steps in progress right now, oldest first; empty for a run that is not active.
	RunningSteps []string
	ChildIDs     []string
	Now          *NowBar
	Avatar       SubagentAvatar
}

// NowBar is what the Now bar of an active run says.
type NowBar struct {
	// Mode is "step" while a step is in progress and "idle" when none is.
	Mode    string
	Warning bool
	Label   string
	// Object is the step's object on one line (the first line of a command).
	Object string
	// More counts the other steps in progress besides the one shown.
	More int64
	// MoreLabel is "+N running" for More; empty when none.
	MoreLabel string
	// Tooltip is the verb and the whole command, then "+N running".
	Tooltip string
}

// SubagentAvatar is the avatar of one run on the header button.
type SubagentAvatar struct {
	// Initial is one letter or digit of the title; empty when there is none.
	Initial string
	// Tint indexes the four non-status tones; it is stable for as long as the run id lives.
	Tint int
	// Status is "active", "danger" or "none".
	Status string
}

// SubagentsView is the runs of a session and the summary the header button shows.
type SubagentsView struct {
	Runs               []SubagentRun
	Total, ActiveCount int64
	Failed             int64
	Headline           string
	Tooltip, AriaLabel string
	Overflow           int64
	OverflowLabel      string
	Specs              map[string]RowSpec
	childrenByRun      map[string][]*RowItem
}

const (
	maxAvatars  = 3
	maxHeadline = 80
	maxCount    = 99
	tintCount   = 4
)

func isActivePhase(phase string) bool { return phase == PhaseRunning || phase == PhaseBackground }

// isRunningStep is a tool step in progress. Messages and thoughts stream, and a notice (a hook run, a
// compaction) is not a tool step: none of them is "the step".
func isRunningStep(item *RowItem) bool {
	switch string(item.Kind) {
	case string(AssistantMessage), string(Reasoning), string(UserMessage), string(Notice):
		return false
	}
	return item.IsRunning()
}

func stepText(spec *RowSpec) string {
	object := oneLine(spec.Object)
	if object == "" {
		return spec.Label
	}
	return spec.Label + " " + object
}

func nowBar(phase string, steps []*RowItem, specs map[string]RowSpec) *NowBar {
	if !isActivePhase(phase) {
		return nil
	}
	focus := newestStep(steps, specs)
	if focus == nil {
		label := labelThinking
		if phase == PhaseBackground {
			label = "Waiting for the next step"
		}
		return &NowBar{Mode: "idle", Label: label, Tooltip: label}
	}
	spec := specs[focus.ID]
	object := oneLine(spec.Object)
	whole := object
	if spec.Verb == VerbRan && spec.Command != "" {
		whole = strings.TrimSpace(spec.Command)
	}
	base := spec.Label
	if whole != "" {
		base += " " + whole
	}
	more := int64(len(steps) - 1)
	bar := &NowBar{Mode: "step", Warning: spec.Warning, Label: spec.Label, Object: object, More: more, Tooltip: base}
	bar.MoreLabel = moreRunningLabel(more)
	if more > 0 {
		bar.Tooltip += "\n" + bar.MoreLabel
	}
	return bar
}

// newestStep is the step a run is on: the last one that waits for the user, else the last one running.
func newestStep(steps []*RowItem, specs map[string]RowSpec) *RowItem {
	var newest *RowItem
	for _, step := range steps {
		if newest == nil || specs[step.ID].Warning || !specs[newest.ID].Warning {
			newest = step
		}
	}
	return newest
}

// ExtractSubagents reads the subagent runs of items (oldest first), attaching the nested items matched by
// task id or parent id. Active runs come first, then newest first.
func ExtractSubagents(items []RowItem, backgroundFallback int64) SubagentsView {
	specs := make(map[string]RowSpec, len(items))
	parentByKey := map[string]string{}
	var parents []*RowItem
	for i := range items {
		item := &items[i]
		specs[item.ID] = InspectRow(item)
		if SubagentPhase(item) == "" {
			continue
		}
		parents = append(parents, item)
		parentByKey[item.ID] = item.ID
		if _, taken := parentByKey[item.Meta.TaskID]; item.Meta.TaskID != "" && !taken {
			parentByKey[item.Meta.TaskID] = item.ID
		}
	}
	view := SubagentsView{Specs: specs, childrenByRun: map[string][]*RowItem{}}
	for i := range items {
		item := &items[i]
		if item.Meta.TaskID == "" || IsEmptyReasoning(item) {
			continue
		}
		if parent := parentByKey[item.Meta.TaskID]; parent != "" && parent != item.ID {
			view.childrenByRun[parent] = append(view.childrenByRun[parent], item)
		}
	}
	for i := len(parents) - 1; i >= 0; i-- {
		view.Runs = append(view.Runs, view.run(parents[i], specs))
	}
	sort.SliceStable(view.Runs, func(a, b int) bool {
		return isActivePhase(view.Runs[a].Phase) && !isActivePhase(view.Runs[b].Phase)
	})
	view.summarize(backgroundFallback)
	return view
}

func (v *SubagentsView) run(item *RowItem, specs map[string]RowSpec) SubagentRun {
	phase := SubagentPhase(item)
	spec := specs[item.ID]
	children := v.childrenByRun[item.ID]
	var work int64
	var steps []*RowItem
	run := SubagentRun{
		ID: item.ID, PhaseLabel: PhaseLabel(phase), TaskID: item.Meta.TaskID, Prompt: item.View.Input, Output: item.View.Text, Phase: phase,
		DurationMillis: item.Meta.DurationMillis, ActiveTool: item.Meta.Tool, Background: item.Meta.Background,
		Title: first(spec.Query, item.View.Title, item.Meta.Tool, "Subagent"),
		Model: recordedModel(item),
	}
	for _, child := range children {
		run.ChildIDs = append(run.ChildIDs, child.ID)
		if child.Kind != AssistantMessage && child.Kind != Reasoning {
			work++
		}
		if isActivePhase(phase) && isRunningStep(child) {
			steps = append(steps, child)
			run.RunningSteps = append(run.RunningSteps, child.ID)
		}
	}
	run.StepCount = max(item.Meta.StepCount, work)
	line, danger, hasLine := subagentStatusLine(item)
	run.Danger = hasLine && danger
	switch newest := newestStep(steps, specs); {
	case newest != nil:
		step := specs[newest.ID]
		run.StatusLine = stepText(&step)
	case hasLine:
		run.StatusLine = line
	case run.StepCount <= 0:
		run.StatusLine = textRunning
	default:
		run.StatusLine = "Running · " + plural(run.StepCount, "step", "steps")
	}
	run.Now = nowBar(phase, steps, specs)
	run.Avatar = avatarOf(&run)
	return run
}

var modelName = regexp.MustCompile(`^claude-([a-z]+)((?:-\d{1,2})+)(?:-\d{8})?$`)

// modelDisplayName writes "claude-sonnet-4-6" as "Sonnet 4.6"; any other name is kept as given.
func modelDisplayName(model string) string {
	name := strings.TrimSpace(model)
	match := modelName.FindStringSubmatch(name)
	if match == nil {
		return name
	}
	family := strings.ToUpper(match[1][:1]) + match[1][1:]
	return family + " " + strings.ReplaceAll(match[2][1:], "-", ".")
}

// recordedModel is the model the subagent's item records, empty when it records none.
func recordedModel(item *RowItem) string { return modelDisplayName(KnownModel(item.Meta.Model)) }

// childModel is the model for the transcript of a run that records none (stored before it did): its first
// message that names one, else any child. A deeper subagent's child can answer here, so the card label never
// uses it.
func childModel(children []*RowItem) string {
	for _, child := range children {
		if child.Kind == AssistantMessage && KnownModel(child.Meta.Model) != "" {
			return modelDisplayName(child.Meta.Model)
		}
	}
	for _, child := range children {
		if KnownModel(child.Meta.Model) != "" {
			return modelDisplayName(child.Meta.Model)
		}
	}
	return ""
}

// KnownModel is id when it names a model, else empty: a vendor marks a message it wrote itself with a
// placeholder such as "<synthetic>".
func KnownModel(id string) string {
	id = strings.TrimSpace(id)
	if strings.HasPrefix(id, "<") {
		return ""
	}
	return id
}

// fnv1a is the hash that keeps a run's tint for as long as its id lives.
func fnv1a(text string) uint32 {
	hash := uint32(0x811c9dc5)
	for i := range len(text) {
		hash ^= uint32(text[i])
		hash *= 0x01000193
	}
	return hash
}

// initialOf is the first letter or digit of the title, upper-cased unless that would make it longer.
func initialOf(title string) string {
	for _, r := range title {
		if !unicode.IsLetter(r) && !unicode.IsDigit(r) {
			continue
		}
		upper := strings.ToUpper(string(r))
		if len([]rune(upper)) == 1 {
			return upper
		}
		return string(r)
	}
	return ""
}

func avatarOf(run *SubagentRun) SubagentAvatar {
	status := "none"
	switch {
	case isActivePhase(run.Phase):
		status = "active"
	case run.Danger:
		status = "danger"
	}
	return SubagentAvatar{Initial: initialOf(run.Title), Tint: int(fnv1a(run.ID) % tintCount), Status: status}
}

func clip(text string) string {
	runes := []rune(text)
	if len(runes) <= maxHeadline {
		return text
	}
	return strings.TrimRight(string(runes[:maxHeadline-1]), " \t\n") + "…"
}

// summarize fills the header summary. backgroundFallback is how many background runs the client knows of
// from another source (the vendor's own task list): the view counts at least that many, and counts them as
// active, though their items may be older than anything the host scanned.
func (v *SubagentsView) summarize(backgroundFallback int64) {
	for i := range v.Runs {
		if isActivePhase(v.Runs[i].Phase) {
			v.ActiveCount++
		}
		if v.Runs[i].Avatar.Status == "danger" {
			v.Failed++
		}
	}
	v.Total = max(int64(len(v.Runs)), backgroundFallback)
	v.ActiveCount = max(v.ActiveCount, backgroundFallback)
	if v.Total == 0 {
		return
	}
	if len(v.Runs) > 0 {
		v.Headline = v.Runs[0].Title
	} else {
		v.Headline = itoa(v.ActiveCount) + " running"
	}
	shown := min(v.Total, maxAvatars)
	v.Overflow = v.Total - shown
	v.OverflowLabel = "+" + itoa(v.Overflow)
	if v.Overflow > maxCount {
		v.OverflowLabel = itoa(maxCount) + "+"
	}
	parts := []string{itoa(v.Total) + " total"}
	if v.ActiveCount > 0 {
		parts = []string{itoa(v.ActiveCount) + " running", itoa(v.Total) + " total"}
	}
	if v.Failed > 0 {
		parts = append(parts, itoa(v.Failed)+" failed")
	}
	counts := strings.Join(parts, ", ")
	v.Tooltip = counts
	if len(v.Runs) > 0 && v.Headline != "" {
		v.Tooltip = clip(v.Headline) + " · " + counts
	}
	v.AriaLabel = ariaLabel(v)
}

func ariaLabel(v *SubagentsView) string {
	noun := func(count int64) string {
		if count == 1 {
			return "subagent"
		}
		return "subagents"
	}
	tail := ""
	if v.Failed > 0 {
		tail = ", " + itoa(v.Failed) + " failed"
	}
	if v.ActiveCount > 0 {
		return itoa(v.ActiveCount) + " running " + noun(v.ActiveCount) + ", " + itoa(v.Total) + " total" + tail + ". Open subagents"
	}
	return itoa(v.Total) + " " + noun(v.Total) + tail + ". Open subagents"
}

// SubagentPage says which part of a run's transcript a page holds. The zero value is the whole run.
type SubagentPage struct {
	// Older is set on a page older than the newest: it ends before the report and the live dots.
	Older bool
	// More is set when older children were left out: the page starts after the prompt and the model line.
	More bool
}

// SubagentTranscript is the Transcript view of one run, through the lead's own projection: the prompt as a
// user message, a model line, the children grouped as the lead's are, the final report when it adds
// something, and the live dots while the run works. The prompt and the model line belong to the oldest page
// and the report and the live dots to the newest (page). ok is false when the run is not in the view.
func (v *SubagentsView) SubagentTranscript(runID string, zone *time.Location, page SubagentPage) (Projection, bool) {
	var run *SubagentRun
	for i := range v.Runs {
		if v.Runs[i].ID == runID {
			run = &v.Runs[i]
		}
	}
	if run == nil {
		return Projection{}, false
	}
	children := v.childrenByRun[runID]
	body := subagentBody(children)
	inner := Project(body, &ProjectOptions{Running: isActivePhase(run.Phase), NoFooters: true, Zone: zone})
	rows := headRows(run, children, page)
	for _, row := range inner.Rows {
		if row.Group != nil {
			row.Group.decorate()
		}
		rows = append(rows, row)
	}
	texts := make(map[string]string, len(body))
	for i := range body {
		texts[body[i].ID] = body[i].View.Text
	}
	if !page.Older {
		rows = append(rows, tailRows(run, inner.Rows, texts)...)
	}
	return Projection{Rows: rows, Specs: inner.Specs, Order: inner.Order, Messages: inner.Messages}, true
}

// headRows are the prompt and the model line that open a run's transcript; only the oldest page has them.
func headRows(run *SubagentRun, children []*RowItem, page SubagentPage) []Row {
	rows := []Row{}
	if page.More {
		return rows
	}
	if strings.TrimSpace(run.Prompt) != "" {
		rows = append(rows, Row{Key: "prompt:" + run.ID, Type: RowPrompt, Text: run.Prompt})
	}
	model := run.Model
	if model == "" {
		model = childModel(children)
	}
	if model != "" {
		rows = append(rows, Row{Key: "model:" + run.ID, Type: RowModel, Label: model})
	}
	return rows
}

// subagentBody is the children a run's transcript shows: messages with no text are left out, and each child is
// detached from the task so it projects as a row of its own.
func subagentBody(children []*RowItem) []RowItem {
	body := make([]RowItem, 0, len(children))
	for _, child := range children {
		if child.Kind == AssistantMessage && strings.TrimSpace(child.View.Text) == "" {
			continue
		}
		detached := *child
		detached.Meta.TaskID = ""
		body = append(body, detached)
	}
	return body
}

// decorate gives a group of a subagent transcript its open state: a group opens by itself only when it has a
// failed call and none running. The failed count is the pill (FailedLabel) alone, not part of the header.
func (g *Group) decorate() {
	g.OpenByDefault = !g.Running && g.Failed > 0
}

// tailRows are the report, the live dots and the empty row that close a subagent transcript.
func tailRows(run *SubagentRun, body []Row, texts map[string]string) []Row {
	report := strings.TrimSpace(run.Output)
	hasReport := report != "" && report != lastAssistantText(body, texts)
	var rows []Row
	if hasReport {
		rows = append(rows, Row{Key: "report:" + run.ID, Type: RowReport, Text: run.Output})
	}
	active := isActivePhase(run.Phase)
	switch {
	case len(body) == 0 && !hasReport:
		rows = append(rows, Row{Key: "empty:" + run.ID, Type: RowEmpty, Active: active})
	case active:
		rows = append(rows, Row{Key: "live:" + run.ID, Type: RowLive})
	}
	return rows
}

// lastAssistantText is the text of the last assistant row of the body, trimmed; empty when there is none.
func lastAssistantText(body []Row, texts map[string]string) string {
	for i := len(body) - 1; i >= 0; i-- {
		if body[i].Type == RowAssistant {
			return strings.TrimSpace(texts[body[i].ItemID])
		}
	}
	return ""
}
