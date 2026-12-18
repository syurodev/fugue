package transcript

// cutHead is the id of the item that truly starts the work group a window cut in two. older holds the items
// of the cut turn before the window, oldest first; only metadata is read, so they need no view. It runs the
// builder's own skip and walk rules over older and the window together, so what the builder draws is what
// decides the head: children whose parent lies outside the window, notices that carry a task id and thoughts
// between the work all follow the same rules as the rows. The head is the first item of the group that holds
// the window's first drawn row; it is empty when that row is not a group or the group starts in the window.
func cutHead(older, window []RowItem, specs map[string]RowSpec, known map[string]string) string {
	items := make([]RowItem, 0, len(older)+len(window))
	items = append(items, older...)
	items = append(items, window...)
	all := make(map[string]RowSpec, len(items))
	for i := range older {
		spec := InspectRow(&older[i])
		// No view is read for these: a thought may be empty, so it never decides a group.
		spec.Hidden = older[i].Kind == Reasoning || isInvisible(&older[i])
		all[older[i].ID] = spec
	}
	inWindow := make(map[string]bool, len(window))
	for i := range window {
		all[window[i].ID] = specs[window[i].ID]
		inWindow[window[i].ID] = true
	}
	b := newRowBuilder(items, all, &ProjectOptions{KnownParents: known})
	b.walk(map[string]string{})
	for i := range b.rows {
		row := &b.rows[i]
		if row.Group == nil {
			if inWindow[row.ItemID] {
				return ""
			}
			continue
		}
		if !slicesAnyIn(row.Group.ItemIDs, inWindow) {
			continue
		}
		if inWindow[row.Group.ItemIDs[0]] {
			return ""
		}
		return row.Group.ItemIDs[0]
	}
	return ""
}

func slicesAnyIn(ids []string, set map[string]bool) bool {
	for _, id := range ids {
		if set[id] {
			return true
		}
	}
	return false
}
