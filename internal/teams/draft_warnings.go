package teams

import "slices"

// draftWarnings lists the lines the card shows beside a node: a role missing
// from the catalog, a model the vendor does not list, an effort the model does
// not offer and overlapping write scopes. Removed nodes and the lead say
// nothing, and nothing unknown is called wrong.
func draftWarnings(r *resolved, facts *DraftFacts) []DraftWarning {
	var out []DraftWarning
	roleOf := map[string]*roleState{}
	for i := range r.roles {
		roleOf[r.roles[i].name] = &r.roles[i]
	}
	var live []*DraftTask
	for i := range r.base.Tasks {
		if t := &r.base.Tasks[i]; !r.isRemoved(t.ID) {
			live = append(live, t)
		}
	}
	for _, t := range live {
		if t.HierarchyRole == string(RoleLead) {
			continue
		}
		out = append(out, nodeWarnings(t, roleOf[t.CatalogRole], facts)...)
	}
	scopes := make([][]draftScope, len(live))
	for i, t := range live {
		scopes[i] = trimDraftScopes(t.WriteScope)
	}
	for i, a := range live {
		for j := i + 1; j < len(live); j++ {
			b := live[j]
			if !scopeSetsOverlap(scopes[i], scopes[j]) {
				continue
			}
			out = append(out,
				DraftWarning{Kind: DraftWarnOverlap, TaskID: a.FullID, Message: "Write scope overlaps " + labelOf(b) + "."},
				DraftWarning{Kind: DraftWarnOverlap, TaskID: b.FullID, Message: "Write scope overlaps " + labelOf(a) + "."})
		}
	}
	return out
}

func labelOf(t *DraftTask) string {
	if t.CatalogRole != "" {
		return t.CatalogRole
	}
	return t.FullID
}

func nodeWarnings(t *DraftTask, role *roleState, facts *DraftFacts) []DraftWarning {
	var out []DraftWarning
	if facts != nil && facts.CatalogRoles != nil && t.CatalogRole != "" {
		if _, ok := facts.CatalogRoles[t.CatalogRole]; !ok {
			out = append(out, DraftWarning{Kind: DraftWarnNewRole, TaskID: t.FullID, Message: t.CatalogRole + " is not in the role catalog."})
		}
	}
	model, effort := t.Model, t.Effort
	if role != nil {
		model, effort = role.model, role.effort
	}
	return append(out, draftModelWarnings(t, model, effort, facts)...)
}

// draftModelWarnings flags a model the vendor does not list and an effort the
// model does not offer; an unknown list or level set says nothing.
func draftModelWarnings(t *DraftTask, model, effort string, facts *DraftFacts) []DraftWarning {
	var out []DraftWarning
	if listed, known := facts.listed(t.Vendor); known && model != "" && !slices.Contains(listed, model) {
		out = append(out, DraftWarning{Kind: DraftWarnModelUnavailable, TaskID: t.FullID, Message: model + " is not offered by " + t.Vendor + "."})
	}
	if ids, known := facts.effortIDs(t.Vendor, model); known && effort != "" && !slices.Contains(ids, effort) {
		name := model
		if name == "" {
			name = t.Vendor
		}
		out = append(out, DraftWarning{Kind: DraftWarnEffortUnsupport, TaskID: t.FullID, Message: effort + " effort is not supported for " + name + "."})
	}
	return out
}
