package transcript

// The inside of a work group: its entries, folds, header, running state and duration.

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
	group.FailedLabel = failedLabel(group.Failed)
	group.DurationMillis = workedMillis(members)
	group.Header = workedLabel(group.DurationMillis)
	if group.Running {
		group.Header = currentStep(members, specs)
	}
	b.finishEntries(group, specs)
}

// finishEntries gives the subagent lines of a group their nested line and their step badge.
func (b *rowBuilder) finishEntries(group *Group, specs map[string]RowSpec) {
	for i := range group.Entries {
		entry := &group.Entries[i]
		if entry.Summary {
			continue
		}
		if len(entry.Children) > 0 {
			// Nested actions of a running subagent are open: the run is the thing being watched.
			entry.NestedLabel, entry.NestedOpenByDefault = nestedLabel(len(entry.Children)), openNested(b.byID[entry.ItemID])
		}
		spec := specs[entry.ItemID]
		if spec.Verb != VerbSubagent || spec.StatusLine != "" {
			continue
		}
		// A foreground run shows the steps it reports, or the nested items it has, whichever is more.
		if tally := max(int64(len(entry.Children)), b.byID[entry.ItemID].Meta.StepCount); tally > 0 {
			spec.Tally = tally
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
		out = appendRun(out, top[start:end], verbs[start], children, specs)
		start = end
	}
	return out
}

// appendRun folds a run of one verb when it is long enough. Rows that wait for the user or carry nested
// subagent work, or name a resumed run, stay visible; they are never folded away.
func appendRun(out []GroupEntry, run []*RowItem, verb string, children map[string][]string, specs map[string]RowSpec) []GroupEntry {
	nested := false
	for _, item := range run {
		nested = nested || len(children[item.ID]) > 0 || specs[item.ID].ResumedRunID != ""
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
