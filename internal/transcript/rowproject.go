package transcript

// The transcript as rows (desktop-app §5.4): messages stand alone and the work items of one turn between
// two messages fold into one "Worked for …" group. A thought between two work items belongs to that group;
// a thought before the first one, or after the last one, keeps its own row. Inside a group, four or more
// neighbours of one verb fold into one summary.

// Row types.
const (
	RowUser      = "user"
	RowAssistant = "assistant"
	RowReasoning = "reasoning"
	RowWork      = "work"
	RowOther     = "other"
	// The rows only a subagent transcript has.
	RowPrompt = "prompt"
	RowModel  = "model"
	RowReport = "report"
	RowLive   = "live"
	RowEmpty  = "empty"
)

// SummaryMinRun is how many neighbours of one verb fold into one line (v0.11).
const SummaryMinRun = 4

// Row is one top-level row. A row of a single item names it in ItemID; a work row carries its Group.
type Row struct {
	// Key is stable while the row exists: the item id, or "work:<first item id>" for a group.
	Key, Type, ItemID string
	// Text, Label and Active serve the rows only a subagent transcript has: the prompt and the report carry
	// their Text, the model line its Label, and an empty row says whether the run is still active.
	Text, Label string
	Active      bool
	// Footer is the quiet line of a completed assistant turn.
	Footer string
	Group  *Group
}

// Group is one "Worked for …" group.
type Group struct {
	ItemIDs []string
	// Header is "Worked for 19s", or the step in progress while the group runs.
	Header         string
	Running        bool
	Failed         int64
	DurationMillis int64
	Entries        []GroupEntry
	// OpenByDefault is set only in a subagent transcript: a group with a failed call and no running one.
	OpenByDefault bool
}

// GroupEntry is one line of a group: a single item (with the nested items of a subagent) or a fold.
type GroupEntry struct {
	Key string
	// Summary marks a fold: Verb and Label describe it and ItemIDs lists its items.
	Summary  bool
	ItemID   string
	Children []string
	Verb     string
	Label    string
	ItemIDs  []string
}

// Projection is the rows of a window of items and the presentation of every item in it.
type Projection struct {
	Rows []Row
	// Order lists every item of the window, hidden ones included, oldest first; Specs is keyed by their ids.
	Order []ItemRef
	Specs map[string]RowSpec
}

// ItemRef names an item at a revision and its place in the session.
type ItemRef struct {
	ID                 string
	Sequence, Revision uint64
}

// ProjectOptions are the facts about the session the projection needs.
type ProjectOptions struct {
	// Vendor names the session's vendor, for the exit notice.
	Vendor string
	// Running is true while the session works: its newest turn has no footer yet.
	Running bool
	// NoFooters leaves the completed-turn footers out, as a subagent transcript does.
	NoFooters bool
}

// Project builds the rows of items, oldest first. The window should start at the start of a turn, so
// that a group, a fold and a footer are never cut; the host aligns its windows that way.
func Project(items []RowItem, options ProjectOptions) Projection {
	specs := make(map[string]RowSpec, len(items))
	for i := range items {
		item := &items[i]
		spec := InspectRow(item)
		spec.fillDetail(item, options.Vendor)
		spec.Hidden = IsEmptyReasoning(item) || isInvisible(item)
		specs[item.ID] = spec
	}
	builder := newRowBuilder(items, specs)
	footers := map[string]string{}
	if !options.NoFooters {
		footers = turnFooters(items, options.Running)
	}
	builder.walk(footers)
	projection := Projection{Rows: builder.rows, Specs: specs, Order: make([]ItemRef, len(items))}
	for i := range items {
		projection.Order[i] = ItemRef{ID: items[i].ID, Sequence: items[i].Sequence, Revision: items[i].Revision}
	}
	for i := range projection.Rows {
		if group := projection.Rows[i].Group; group != nil {
			builder.finishGroup(group, specs)
		}
	}
	return projection
}

type rowBuilder struct {
	items           []RowItem
	specs           map[string]RowSpec
	byID            map[string]*RowItem
	parents         map[string]string
	compactionTurns map[string]bool
	rows            []Row
	pending         []*RowItem
	pendingIDs      map[string]bool
}

func newRowBuilder(items []RowItem, specs map[string]RowSpec) *rowBuilder {
	b := &rowBuilder{
		items: items, specs: specs, byID: make(map[string]*RowItem, len(items)), compactionTurns: map[string]bool{},
		pendingIDs: map[string]bool{},
	}
	for i := range items {
		b.byID[items[i].ID] = &items[i]
		if compactionPhase(&items[i]) != "" {
			b.compactionTurns[items[i].TurnID] = true
		}
	}
	b.parents = subagentParents(pointers(items), specs)
	return b
}

// subagentParents maps a subagent item's id and its task id to the id of the subagent item.
func subagentParents(items []*RowItem, specs map[string]RowSpec) map[string]string {
	parents := map[string]string{}
	for _, item := range items {
		if SubagentPhase(item) == "" && specs[item.ID].Verb != VerbSubagent {
			continue
		}
		parents[item.ID] = item.ID
		if _, taken := parents[item.Meta.TaskID]; item.Meta.TaskID != "" && !taken {
			parents[item.Meta.TaskID] = item.ID
		}
	}
	return parents
}

func pointers(items []RowItem) []*RowItem {
	out := make([]*RowItem, len(items))
	for i := range items {
		out[i] = &items[i]
	}
	return out
}

func parentOf(item *RowItem, parents map[string]string) string {
	if item.Meta.TaskID == "" {
		return ""
	}
	if parent := parents[item.Meta.TaskID]; parent != item.ID {
		return parent
	}
	return ""
}

func isWorkKind(kind Kind) bool {
	return kind == ToolCall || kind == FileChange || kind == Subagent || kind == Command
}

func isHookNotice(item *RowItem) bool { return item.Kind == Notice && item.Meta.Code == codeHook }

func (b *rowBuilder) push(item *RowItem) {
	b.pending = append(b.pending, item)
	b.pendingIDs[item.ID] = true
}

func (b *rowBuilder) clear() {
	b.pending = nil
	b.pendingIDs = map[string]bool{}
}

// flush closes the pending run into rows.
func (b *rowBuilder) flush() {
	if len(b.pending) == 0 {
		return
	}
	defer b.clear()
	// A compaction turn's hook runs are not work: without a tool or approval beside them they stand as quiet
	// rows next to the compaction instead of a "Worked for 53ms" group (FUG-270).
	if b.compactionTurns[b.pending[0].TurnID] && allHooks(b.pending) {
		for _, hook := range b.pending {
			b.rows = append(b.rows, Row{Key: hook.ID, Type: RowOther, ItemID: hook.ID})
		}
		return
	}
	// A thought that ends the run has no work after it: it leaves the group and stands as its own row.
	end := len(b.pending)
	for end > 0 && b.pending[end-1].Kind == Reasoning {
		end--
	}
	if end > 0 {
		ids := make([]string, end)
		for i, item := range b.pending[:end] {
			ids[i] = item.ID
		}
		b.rows = append(b.rows, Row{Key: "work:" + ids[0], Type: RowWork, Group: &Group{ItemIDs: ids}})
	}
	for _, thought := range b.pending[end:] {
		b.rows = append(b.rows, Row{Key: thought.ID, Type: RowReasoning, ItemID: thought.ID})
	}
}

func allHooks(items []*RowItem) bool {
	for _, item := range items {
		if !isHookNotice(item) {
			return false
		}
	}
	return true
}

// skipped is an item the lead's rows never draw: it draws nothing, or it belongs to a subagent's own view.
func (b *rowBuilder) skipped(item *RowItem) bool {
	if b.specs[item.ID].Hidden {
		return true
	}
	// A subagent's own messages and thoughts belong to the subagents view even when its parent row is
	// outside the loaded window and so cannot be resolved here.
	if (item.Kind == AssistantMessage || item.Kind == Reasoning) && item.Meta.TaskID != "" {
		return true
	}
	if parent := parentOf(item, b.parents); parent != "" {
		// Child work items only ride the lead's current work group when their parent is in it.
		return !isWorkKind(item.Kind) || !b.pendingIDs[parent]
	}
	return false
}

func (b *rowBuilder) walk(footers map[string]string) {
	for i := range b.items {
		item := &b.items[i]
		if b.skipped(item) {
			continue
		}
		// Only a thought inside a run of work folds in; one that starts a segment stands alone.
		folded := item.Kind == Reasoning && len(b.pending) > 0 && b.pending[0].TurnID == item.TurnID
		if isWorkKind(item.Kind) || isHookNotice(item) || folded {
			if len(b.pending) > 0 && b.pending[0].TurnID != item.TurnID {
				b.flush()
			}
			b.push(item)
			continue
		}
		b.flush()
		b.standalone(item, footers)
	}
	b.flush()
}

func (b *rowBuilder) standalone(item *RowItem, footers map[string]string) {
	switch string(item.Kind) {
	case string(UserMessage):
		b.rows = append(b.rows, Row{Key: item.ID, Type: RowUser, ItemID: item.ID})
	case string(AssistantMessage):
		b.rows = append(b.rows, Row{Key: item.ID, Type: RowAssistant, ItemID: item.ID, Footer: footers[item.ID]})
	case string(Reasoning):
		b.rows = append(b.rows, Row{Key: item.ID, Type: RowReasoning, ItemID: item.ID})
	case string(Approval):
		// An approval or question that waits for the user is a work row too (a warning row in the group).
		b.push(item)
	default:
		b.rows = append(b.rows, Row{Key: item.ID, Type: RowOther, ItemID: item.ID})
	}
}

// finishGroup fills a group's entries, header, running state and duration.
func (b *rowBuilder) finishGroup(group *Group, specs map[string]RowSpec) {
	members := make([]*RowItem, len(group.ItemIDs))
	for i, id := range group.ItemIDs {
		members[i] = b.byID[id]
	}
	group.Entries = groupEntries(members, specs)
	for _, item := range members {
		if item.IsRunning() {
			group.Running = true
		}
		if item.Meta.Status == statusFailed {
			group.Failed++
		}
	}
	group.DurationMillis = workedMillis(members)
	group.Header = workedLabel(group.DurationMillis)
	if group.Running {
		group.Header = currentStep(members, specs)
	}
	for _, entry := range group.Entries {
		if entry.Summary || len(entry.Children) == 0 {
			continue
		}
		spec := specs[entry.ItemID]
		if spec.Verb == VerbSubagent && spec.StatusLine == "" {
			spec.Tally = max(int64(len(entry.Children)), b.byID[entry.ItemID].Meta.StepCount)
			specs[entry.ItemID] = spec
		}
	}
}

// groupEntries splits the items of a group into single lines and folds.
func groupEntries(items []*RowItem, specs map[string]RowSpec) []GroupEntry {
	parents := subagentParents(items, specs)
	children := map[string][]string{}
	var top []*RowItem
	for _, item := range items {
		if parent := parentOf(item, parents); parent != "" {
			children[parent] = append(children[parent], item.ID)
			continue
		}
		top = append(top, item)
	}
	verbs := make([]string, len(top))
	for i, item := range top {
		verbs[i] = specs[item.ID].Verb
		if item.Kind == Reasoning {
			verbs[i] = verbThought
		}
	}
	var out []GroupEntry
	for start := 0; start < len(top); {
		end := start
		for end < len(top) && verbs[end] == verbs[start] {
			end++
		}
		out = appendRun(out, top[start:end], verbs[start], children)
		start = end
	}
	return out
}

// appendRun folds a run of one verb when it is long enough. Rows that wait for the user or carry nested
// subagent work stay visible; they are never folded away.
func appendRun(out []GroupEntry, run []*RowItem, verb string, children map[string][]string) []GroupEntry {
	nested := false
	for _, item := range run {
		nested = nested || len(children[item.ID]) > 0
	}
	foldable := verb != verbThought && verb != VerbApproval && verb != VerbQuestion
	if foldable && len(run) >= SummaryMinRun && !nested {
		ids := make([]string, len(run))
		for i, item := range run {
			ids[i] = item.ID
		}
		return append(out, GroupEntry{
			Key: "sum:" + ids[0], Summary: true, Verb: verb, Label: SummaryLabel(verb, int64(len(run))), ItemIDs: ids,
		})
	}
	for _, item := range run {
		out = append(out, GroupEntry{Key: item.ID, ItemID: item.ID, Children: children[item.ID]})
	}
	return out
}

// workedMillis is the first item's start to the last item's end when the host gave times, else the sum of
// the tool durations.
func workedMillis(items []*RowItem) int64 {
	if len(items) == 0 {
		return 0
	}
	start, end := items[0].CreatedAt, items[len(items)-1].UpdatedAt
	if !start.IsZero() && !end.IsZero() && end.After(start) {
		if wall := end.Sub(start).Milliseconds(); wall > 0 {
			return wall
		}
	}
	var total int64
	for _, item := range items {
		total += item.Meta.DurationMillis
	}
	return total
}

func workedLabel(millis int64) string {
	if millis > 0 {
		return "Worked for " + FormatDuration(millis)
	}
	return "Worked"
}

// currentStep is the step in progress, for the header of a running group.
func currentStep(items []*RowItem, specs map[string]RowSpec) string {
	var live *RowItem
	for i := len(items) - 1; i >= 0 && live == nil; i-- {
		if items[i].IsRunning() {
			live = items[i]
		}
	}
	if live == nil && len(items) > 0 {
		live = items[len(items)-1]
	}
	switch {
	case live == nil:
		return "Working…"
	case live.Kind == Reasoning:
		return labelThinking
	}
	spec := specs[live.ID]
	if spec.Object == "" {
		return spec.Label
	}
	return spec.Label + " " + CommandTitle(spec.Object)
}
