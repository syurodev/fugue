package teams

import (
	"slices"
	"strconv"
)

// The kinds of a draft warning.
const (
	DraftWarnNewRole          = "new_role"
	DraftWarnModelUnavailable = "model_unavailable"
	DraftWarnEffortUnsupport  = "effort_unsupported"
	DraftWarnOverlap          = "overlap"
)

// DraftWarning is one line the card shows beside a node.
type DraftWarning struct {
	Kind    string
	TaskID  string
	Message string
}

// DraftRole is one role of the plan as the card edits it.
type DraftRole struct {
	Name           string
	Vendor         string
	Model          string
	Effort         string
	OriginalModel  string
	OriginalEffort string
	// EffortNote is the hint of an effort the model change reset.
	EffortNote string
	Edited     bool
	// ModelChoices are the models the role may pick, current ones included.
	ModelChoices []string
	// EffortChoices are the effort ids the chosen model offers, without Auto;
	// EffortKnown is false while they are unknown.
	EffortChoices []string
	EffortKnown   bool
}

// DraftRow is one node of the plan tree: a proposed task or an added agent.
type DraftRow struct {
	ID       string
	FullID   string
	ParentID string
	Added    bool
	Removed  bool
	Edited   bool
	// Primary marks the first node of a role, the one that edits the role.
	Primary  bool
	Role     string
	Vendor   string
	Model    string
	Effort   string
	Goal     string
	Repo     string
	WorkItem string
}

// TeamItem is a work item of the team as edited; Removed keeps an original
// item in place so the owner can undo it.
type TeamItem struct {
	Key     string
	Removed bool
}

// DraftView is the proposal draft a client draws.
type DraftView struct {
	Roles    []DraftRole
	Rows     []DraftRow
	Warnings []DraftWarning
	// AgentCount is how many agents the proposal would start.
	AgentCount         int
	MaxAgents          int
	MaxDurationSeconds int
	TeamItems          []TeamItem
	Base               string
	BaseEdited         bool
	// AddableRoles are the roles an added agent may take.
	AddableRoles []string
	// MissingRepos are the plan-local ids of the agents without a repository
	// under a root that needs one.
	MissingRepos []string
	// RepoBlock says why the card cannot be approved for want of a repository.
	RepoBlock string
	Changed   bool
	// Problem is the first refusal that keeps the edits from being sent; nil
	// when there is none.
	Problem error
}

// ViewDraft draws the proposal with the owner's edits applied. facts may be nil.
func ViewDraft(base *DraftBase, edits *DraftEdits, facts *DraftFacts) (*DraftView, error) {
	r, err := resolveDraft(base, edits, facts)
	if err != nil {
		return nil, err
	}
	pe, err := r.edits()
	if err != nil {
		return nil, err
	}
	v := &DraftView{
		MaxAgents: r.maxAgents, MaxDurationSeconds: r.maxDuration, Base: r.baseBranch, BaseEdited: r.baseChanged,
		MissingRepos: r.missingRepos(), Changed: pe.Changed, Problem: pe.Problem,
	}
	v.RepoBlock = repoBlockMessage(r)
	v.fillRoles(r, facts)
	v.fillRows(r)
	v.fillTeamItems(r)
	v.Warnings = draftWarnings(r, facts)
	return v, nil
}

func repoBlockMessage(r *resolved) string {
	n := len(r.missingRepos())
	switch {
	case n == 0:
		return ""
	case len(r.base.Repos) == 0:
		return "The workspace folder is not a repository and the host found no repositories directly under it, so these agents cannot start."
	case n == 1:
		return "Choose a repository for 1 agent before approving: the workspace folder is not a repository."
	default:
		return "Choose a repository for " + strconv.Itoa(n) + " agents before approving: the workspace folder is not a repository."
	}
}

func (v *DraftView) fillRoles(r *resolved, facts *DraftFacts) {
	for i := range r.roles {
		s := &r.roles[i]
		role := DraftRole{
			Name: s.name, Vendor: s.vendor, Model: s.model, Effort: s.effort, OriginalModel: s.origModel, OriginalEffort: s.origEffort,
			EffortNote: s.note, Edited: s.modelChanged || s.effortChanged, ModelChoices: modelChoices(s, facts),
		}
		role.EffortChoices, role.EffortKnown = facts.effortIDs(s.vendor, s.model)
		v.Roles = append(v.Roles, role)
		v.AddableRoles = append(v.AddableRoles, s.name)
	}
	if facts != nil {
		for name := range facts.CatalogRoles {
			if !slices.Contains(v.AddableRoles, name) {
				v.AddableRoles = append(v.AddableRoles, name)
			}
		}
	}
	slices.Sort(v.AddableRoles)
}

// modelChoices lists what a role may pick: the vendor's listing, the models
// the catalog's roles use, the proposed model and the current pick.
func modelChoices(s *roleState, facts *DraftFacts) []string {
	var out []string
	add := func(model string) {
		if model != "" && !slices.Contains(out, model) {
			out = append(out, model)
		}
	}
	listed, _ := facts.listed(s.vendor)
	for _, m := range listed {
		add(m)
	}
	if facts != nil {
		for _, m := range facts.CatalogModels[s.vendor] {
			add(m)
		}
	}
	add(s.origModel)
	add(s.model)
	return out
}

func (v *DraftView) fillRows(r *resolved) {
	roleOf := map[string]*roleState{}
	for i := range r.roles {
		roleOf[r.roles[i].name] = &r.roles[i]
	}
	seen := map[string]bool{}
	for i := range r.base.Tasks {
		t := &r.base.Tasks[i]
		row := r.rowOf(t, roleOf[t.CatalogRole])
		if t.CatalogRole != "" && !row.Removed {
			row.Primary, seen[t.CatalogRole] = !seen[t.CatalogRole], true
		}
		if !row.Removed && t.HierarchyRole != string(RoleLead) {
			v.AgentCount++
		}
		v.Rows = append(v.Rows, row)
	}
	for _, a := range r.added {
		v.Rows = append(v.Rows, DraftRow{ID: a.id, ParentID: r.lead, Added: true, Edited: true, Role: a.role, Goal: a.goal, Repo: a.repo})
		v.AgentCount++
	}
}

// rowOf draws one proposed task with the edits of its role, work item and
// repository applied; role is nil for a task without one.
func (r *resolved) rowOf(t *DraftTask, role *roleState) DraftRow {
	row := DraftRow{
		ID: t.ID, FullID: t.FullID, ParentID: t.ParentID, Removed: r.isRemoved(t.ID), Role: t.CatalogRole, Vendor: t.Vendor,
		Model: t.Model, Effort: t.Effort, Goal: t.Goal, Repo: r.repoOf(t), WorkItem: t.WorkItem,
	}
	item, itemEdited := r.taskItem[t.ID]
	if itemEdited {
		row.WorkItem = item
	}
	_, repoEdited := r.taskRepo[t.ID]
	row.Edited = row.Removed || itemEdited || repoEdited
	if role != nil {
		row.Model, row.Effort = role.model, role.effort
		row.Edited = row.Edited || role.modelChanged || role.effortChanged
	}
	return row
}

func (v *DraftView) fillTeamItems(r *resolved) {
	active := r.base.WorkItems
	if r.workItems != nil || r.workItemsChanged {
		active = r.workItems
	}
	for _, key := range r.base.WorkItems {
		v.TeamItems = append(v.TeamItems, TeamItem{Key: key, Removed: !slices.Contains(active, key)})
	}
	for _, key := range active {
		if !slices.Contains(r.base.WorkItems, key) {
			v.TeamItems = append(v.TeamItems, TeamItem{Key: key})
		}
	}
}
