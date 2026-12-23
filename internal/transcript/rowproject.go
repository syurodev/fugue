package transcript

import (
	"maps"
	"time"
)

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
	// FailedLabel is the pill of the failed calls ("2 failed"); empty when none failed.
	FailedLabel string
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
	// NestedLabel ("3 nested actions") and NestedOpenByDefault describe the collapsible line of the items
	// nested under a subagent; empty when none are nested. The step badge (spec Tally) already counts them.
	NestedLabel         string
	NestedOpenByDefault bool
}

// Projection is the rows of a window of items and the presentation of every item in it.
type Projection struct {
	Rows []Row
	// Order lists every item of the window, hidden ones included, oldest first; Specs is keyed by their ids.
	Order []ItemRef
	Specs map[string]RowSpec
	// Messages is the text of every visible user message, assistant message and thought of the window, keyed by
	// item id.
	Messages map[string]MessageText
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
	// MultiAgentCommands names the commands of the vendor that start several model runs; the host reads them
	// from the vendor catalogue.
	MultiAgentCommands []string
	// Running is true while the session works: its newest turn has no footer yet.
	Running bool
	// NoFooters leaves the completed-turn footers out, as a subagent transcript does.
	NoFooters bool
	// KnownParents maps the ids and task ids of the session's subagent items, found outside the window, to
	// the subagent item's id: a child whose parent is known but outside the window is not a row of its own.
	KnownParents map[string]string
	// PartialTurn is true when the window starts inside a turn (the turn was longer than the host reads at
	// once): that turn has no footer, and a group that starts at the window's first item is keyed by the id of
	// the item that truly starts it, so its key does not change when the window moves.
	PartialTurn bool
	// Resumed holds, by id, the subagent items outside the window that a SendMessage row of it brought back.
	Resumed map[string]RowItem
	// Older holds, when PartialTurn, the items of the cut turn that lie before the window (metadata is enough).
	// The projection finds the true head of the cut group from them with its own skip and walk rules.
	Older []RowItem
	// OpenTailTurn is true when the window's last turn goes on in items newer than the window (the next
	// page): that turn is not over here, so it has no footer on this page.
	OpenTailTurn bool
	// TextBudget is the bytes of message text one projection may carry; 0 is MessageTextBudget.
	TextBudget int32
	// Zone is the time zone the clock labels of messages are worded in (the host's local zone); nil is UTC. The
	// labels are fixed at projection time. The host reads its zone once at start, so a change of the OS time
	// zone shows after a host restart; a client that holds an item revision keeps the label it was given.
	Zone *time.Location
}

// Project builds the rows of items, oldest first. The window should start at the start of a turn, so
// that a group, a fold and a footer are never cut; the host aligns its windows that way.
func Project(items []RowItem, options *ProjectOptions) Projection {
	specs := make(map[string]RowSpec, len(items))
	for i := range items {
		item := &items[i]
		spec := InspectRow(item)
		spec.fillDetail(item, options.Vendor)
		if spec.Opens {
			spec.DetailLoading, spec.DetailFailed = labelLoading, labelLoadFailed
		}
		spec.OriginLabel, spec.Chips = originLabel(item), rowChips(item, options)
		spec.Hidden = IsEmptyReasoning(item) || isInvisible(item)
		spec.Annotations = messageAnnotations(item)
		specs[item.ID] = spec
	}
	applyResumedRuns(items, specs, options.Resumed)
	budget := int(options.TextBudget)
	if budget <= 0 {
		budget = MessageTextBudget
	}
	messages := messageTexts(items, specs, budget, options.Zone)
	builder := newRowBuilder(items, specs, options)
	if options.PartialTurn && len(options.Older) > 0 {
		builder.headID = cutHead(options.Older, items, specs, options.KnownParents)
	}
	footers := map[string]string{}
	if !options.NoFooters {
		footers = turnFooters(items, options.Running, cutTurns(items, options))
	}
	builder.walk(footers)
	projection := Projection{Rows: builder.rows, Specs: specs, Messages: messages, Order: make([]ItemRef, len(items))}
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

// cutTurns are the turns of the window a footer would misstate: the first when the window starts inside it,
// the last when it goes on past the window's end.
func cutTurns(items []RowItem, options *ProjectOptions) map[string]bool {
	skip := map[string]bool{}
	if len(items) == 0 {
		return skip
	}
	if options.PartialTurn {
		skip[items[0].TurnID] = true
	}
	if options.OpenTailTurn {
		skip[items[len(items)-1].TurnID] = true
	}
	return skip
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
	headID          string
}

func newRowBuilder(items []RowItem, specs map[string]RowSpec, options *ProjectOptions) *rowBuilder {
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
	b.parents = maps.Clone(options.KnownParents)
	if b.parents == nil {
		b.parents = map[string]string{}
	}
	maps.Copy(b.parents, subagentParents(pointers(items), specs))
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
		b.rows = append(b.rows, Row{Key: "work:" + b.groupHead(ids[0]), Type: RowWork, Group: &Group{ItemIDs: ids}})
	}
	for _, thought := range b.pending[end:] {
		b.rows = append(b.rows, Row{Key: thought.ID, Type: RowReasoning, ItemID: thought.ID})
	}
}

// groupHead is the id a group's key is built from: its first item, except that the first group of a window
// cut inside a turn is keyed by the item that truly starts it.
func (b *rowBuilder) groupHead(first string) string {
	if b.headID != "" && len(b.rows) == 0 && b.pending[0].TurnID == b.items[0].TurnID {
		return b.headID
	}
	return first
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
