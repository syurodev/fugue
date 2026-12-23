package transcript

// The row of a SendMessage that brought an ended subagent back (FUG-592): it names that run, shows the state
// the run is in now and carries its id, so a client can open it. The link is the id the vendor adapter
// recorded on the call; the name and state are read from the subagent item of the same session.

const (
	labelResumedSubagent = "Resumed subagent"
	// resumedTitleCap bounds the name of the run a row shows, in runes: it is the vendor's own text.
	resumedTitleCap = maxHeadline
)

// applyResumedRuns rewrites the rows of the calls that resumed a subagent found in the window or in outside.
// A call whose run is not found, or is not a subagent, keeps reading as the plain call it is.
func applyResumedRuns(items []RowItem, specs map[string]RowSpec, outside map[string]RowItem) {
	var inWindow map[string]*RowItem
	for i := range items {
		item := &items[i]
		if item.Kind != ToolCall || item.Meta.Resumes == "" {
			continue
		}
		if inWindow == nil {
			inWindow = itemsByID(items)
		}
		run := findResumedRun(item.Meta.Resumes, inWindow, outside)
		if run == nil {
			continue
		}
		spec := specs[item.ID]
		applyResumedRun(&spec, run)
		specs[item.ID] = spec
	}
}

func itemsByID(items []RowItem) map[string]*RowItem {
	byID := make(map[string]*RowItem, len(items))
	for i := range items {
		byID[items[i].ID] = &items[i]
	}
	return byID
}

// findResumedRun is the subagent item of that id in the window or in outside; nil when there is none.
func findResumedRun(id string, inWindow map[string]*RowItem, outside map[string]RowItem) *RowItem {
	run := inWindow[id]
	if run == nil {
		if found, ok := outside[id]; ok {
			run = &found
		}
	}
	if run == nil || run.Kind != Subagent {
		return nil
	}
	return run
}

func applyResumedRun(spec *RowSpec, run *RowItem) {
	target := InspectRow(run)
	title := oneLine(target.Query)
	if runes := []rune(title); len(runes) > resumedTitleCap {
		title = string(runes[:resumedTitleCap-1]) + "…"
	}
	spec.ResumedRunID, spec.Label = run.ID, labelResumedSubagent
	spec.Object, spec.Query = title, title
	spec.Path, spec.Command, spec.URL, spec.Dir = "", "", "", ""
	phase := SubagentPhase(run)
	line, danger, ok := subagentStatusLine(run)
	if !ok {
		line = PhaseLabel(phase)
	}
	spec.StatusLine, spec.ResultDanger = line, danger
}
