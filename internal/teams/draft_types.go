package teams

// The team proposal draft (FUG-403). A client draws a pending proposal and
// sends the owner's edits as typed values; these rules turn the two into the
// draft a card shows, its warnings and the versioned edit document the
// decision answer carries (see EditSet). They are pure: the host gathers the
// inputs and no client owns the document format.

// DraftTask is one task of the proposal as the card reads it. IDs are
// plan-local (the team prefix cut), the same ids the edit document uses.
type DraftTask struct {
	ID            string
	FullID        string
	ParentID      string
	HierarchyRole string
	CatalogRole   string
	Vendor        string
	Model         string
	Effort        string
	Goal          string
	WriteScope    []string
	Repo          string
	WorkItem      string
}

// DraftBase is the proposal as the host stores it: what the edits are
// measured against.
type DraftBase struct {
	Tasks []DraftTask
	// Budget is the proposal's team budget; nil reads as no override.
	Budget       *TeamBudget
	WorkItems    []string
	Base         string
	BaseBranches []string
	RepoRequired bool
	Repos        []string
}

// RoleChoice is the owner's pick for one role of the plan. A nil field keeps
// the proposal's value; an Effort pointing at "" is Auto (the vendor default).
type RoleChoice struct {
	Name   string
	Model  *string
	Effort *string
}

// AddedAgent is an agent the owner adds under the lead. The host names it.
type AddedAgent struct {
	Role string
	Goal string
	Repo string
}

// TaskWorkItemChoice sets a task's work item; an empty key clears it.
type TaskWorkItemChoice struct {
	TaskID   string
	WorkItem string
}

// TaskRepoChoice sets the repository of a task under a root that is not one.
type TaskRepoChoice struct {
	TaskID string
	Repo   string
}

// DraftEdits is the owner's typed edit of a proposal. The zero value changes
// nothing; a nil pointer or a false Set flag keeps the proposal's value.
type DraftEdits struct {
	Roles   []RoleChoice
	Removed []string
	Added   []AddedAgent
	// MaxAgents and MaxDurationSeconds are the budget fields; 0 is the host
	// default.
	MaxAgents          *int
	MaxDurationSeconds *int
	// WorkItemsSet marks WorkItems as the team's whole list (empty clears it).
	WorkItemsSet  bool
	WorkItems     []string
	TaskWorkItems []TaskWorkItemChoice
	TaskRepos     []TaskRepoChoice
	// Base is the base branch; "" is the lead's own branch.
	Base *string
}

// DraftFacts is what the host knows beyond the proposal, for warnings and
// choices. A nil map or a false answer reads as unknown, and nothing unknown
// is called wrong.
type DraftFacts struct {
	// CatalogRoles are the workspace catalog's role names; nil while unknown.
	CatalogRoles map[string]struct{}
	// CatalogModels lists, per vendor, the models the catalog's roles use.
	CatalogModels map[string][]string
	// ModelsByVendor lists, per vendor, the models its listing offers.
	ModelsByVendor map[string][]string
	// EffortIDs are the effort ids one model offers; false is unknown.
	EffortIDs func(vendor, model string) ([]string, bool)
}

func (f *DraftFacts) effortIDs(vendor, model string) ([]string, bool) {
	if f == nil || f.EffortIDs == nil {
		return nil, false
	}
	return f.EffortIDs(vendor, model)
}

func (f *DraftFacts) listed(vendor string) ([]string, bool) {
	if f == nil {
		return nil, false
	}
	models, ok := f.ModelsByVendor[vendor]
	return models, ok
}
