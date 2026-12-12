package teams

import (
	"bytes"
	"encoding/json"
)

// EditSetVersion is the document version of the approve-with-edits contract.
// The card answer carries the encoded document in the decision answer's free
// text; F11.7's UI builds against this type (F11.2b row notes).
const EditSetVersion = 1

// MaxEditSetBytes bounds the encoded edit document. It matches the
// interaction answer-text limit, so a card answer can always carry the
// document it was answered with.
const MaxEditSetBytes = 16 * 1024

// RoleEdit changes one role of the decided plan (§5.3 approve with edits).
// A name the plan already resolved edits that role: only vendor, model and
// effort may change, and empty means unchanged; the permission of a resolved
// role is not editable. An unresolved name proposes a new role and requires
// vendor and permission, like a proposal entry.
type RoleEdit struct {
	Name       string     `json:"name"`
	Vendor     Vendor     `json:"vendor,omitempty"`
	Model      string     `json:"model,omitempty"`
	Effort     Effort     `json:"effort,omitempty"`
	Permission Permission `json:"permission,omitempty"`
	// ClearEffort sends the role back to the vendor default (no effort
	// flag). It is its own field, never an Effort token, so no reserved
	// word reaches a vendor argv; with a non-empty Effort it is refused.
	ClearEffort bool `json:"clear_effort,omitempty"`
}

// TaskBudgetEdit replaces one task's §11 budget wholesale; every field of the
// embedded budget applies.
type TaskBudgetEdit struct {
	TaskID string     `json:"task_id"`
	Budget TaskBudget `json:"budget"`
}

// AccountEdit assigns an account to a role (DA-E07). The host validates the
// role against the decided plan and the account against the vendor the role
// resolves to; the assignment travels as the task profile's account.
type AccountEdit struct {
	Role    string `json:"role"`
	Account string `json:"account"`
}

// TaskWorkItemEdit sets or clears one task's work item (TH-12): an empty
// WorkItem removes the naming, so an item the user dropped on the card never
// becomes a link.
type TaskWorkItemEdit struct {
	TaskID   string `json:"task_id"`
	WorkItem string `json:"work_item,omitempty"`
}

// TaskRepoEdit sets one task's repository (FUG-220): the name the owner picked
// on the card for a multi-repository root. Repo is required; the host maps it
// back to a repository it found under the root before the plan is accepted.
type TaskRepoEdit struct {
	TaskID string `json:"task_id"`
	Repo   string `json:"repo"`
}

// EditSet is the typed approve-with-edits document (§5.3). Everything in it
// is untrusted data: it is decoded strictly, re-validated against the role
// catalog and the F11.1 rules, and never logged, never audited (OR-13).
// WorkItems replaces the proposal's team-level item list wholesale (an empty
// list clears it); TaskWorkItems sets or clears per-task items.
type EditSet struct {
	Version       int                `json:"version"`
	Roles         []RoleEdit         `json:"roles,omitempty"`
	RemoveTasks   []string           `json:"remove_tasks,omitempty"`
	AddTasks      []ProposedTask     `json:"add_tasks,omitempty"`
	TaskBudgets   []TaskBudgetEdit   `json:"task_budgets,omitempty"`
	TeamBudget    *TeamBudget        `json:"team_budget,omitempty"`
	Accounts      []AccountEdit      `json:"accounts,omitempty"`
	WorkItems     []string           `json:"work_items,omitempty"`
	TaskWorkItems []TaskWorkItemEdit `json:"task_work_items,omitempty"`
	// TaskRepos sets the repository of existing or added tasks (FUG-220).
	TaskRepos []TaskRepoEdit `json:"task_repos,omitempty"`
	// Base replaces the proposal's base branch (FUG-229); nil keeps it and a
	// pointer to the empty string returns to the lead's own branch. The host
	// validates the name against the repository's local branches.
	Base *string `json:"base,omitempty"`
}

// DecodeEditSet decodes the edit document strictly: unknown fields, wrong
// versions and oversized documents are typed refusals, and the error never
// quotes the document.
func DecodeEditSet(raw []byte) (*EditSet, error) {
	if len(raw) == 0 {
		return &EditSet{Version: EditSetVersion}, nil
	}
	if len(raw) > MaxEditSetBytes {
		return nil, &ValidationError{Field: "edits", Detail: "the edit document is too large", Reason: ErrInvalidSpec}
	}
	decoder := json.NewDecoder(bytes.NewReader(raw))
	decoder.DisallowUnknownFields()
	var edit EditSet
	if err := decoder.Decode(&edit); err != nil {
		return nil, &ValidationError{Field: "edits", Detail: "the edit document does not match the contract", Reason: ErrInvalidSpec}
	}
	if edit.Version != EditSetVersion {
		return nil, &ValidationError{Field: "edits.version", Detail: "unsupported edit document version", Reason: ErrInvalidSpec}
	}
	if err := validateEditBounds(&edit); err != nil {
		return nil, err
	}
	return &edit, nil
}

func validateEditBounds(edit *EditSet) error {
	if len(edit.Roles) > MaxProposalRoles {
		return &ValidationError{Field: "edits.roles", Detail: "an edit carries at most 24 role entries", Reason: ErrInvalidSpec}
	}
	if len(edit.RemoveTasks)+len(edit.AddTasks) > MaxProposalTasks {
		return &ValidationError{Field: "edits.tasks", Detail: "an edit carries at most 64 task changes", Reason: ErrInvalidSpec}
	}
	if err := validateWorkItemKeys("edits.work_items", edit.WorkItems); err != nil {
		return err
	}
	if len(edit.TaskWorkItems) > MaxProposalTasks {
		return &ValidationError{Field: "edits.task_work_items", Detail: "an edit carries at most 64 task work item changes", Reason: ErrInvalidSpec}
	}
	for i := range edit.TaskWorkItems {
		if edit.TaskWorkItems[i].TaskID == "" {
			return &ValidationError{Field: "edits.task_work_items.task_id", Detail: detailTaskIDRequired, Reason: ErrInvalidSpec}
		}
	}
	if len(edit.TaskRepos) > MaxProposalTasks {
		return &ValidationError{Field: "edits.task_repos", Detail: "an edit carries at most 64 task repository changes", Reason: ErrInvalidSpec}
	}
	for i := range edit.TaskRepos {
		if edit.TaskRepos[i].TaskID == "" {
			return &ValidationError{Field: "edits.task_repos.task_id", Detail: detailTaskIDRequired, Reason: ErrInvalidSpec}
		}
		if edit.TaskRepos[i].Repo == "" {
			return &ValidationError{Field: "edits.task_repos.repo", Detail: "a repository edit names a repository", Reason: ErrInvalidSpec}
		}
		if err := ValidateRepoPath(edit.TaskRepos[i].Repo); err != nil {
			return err
		}
	}
	return nil
}

// ApplyEdits applies a decoded edit document to the proposed plan and returns
// the edited plan for the caller to re-validate with ValidateProposal (F11.1
// rules against the role catalog). Account assignments are checked with accounts. Role edits of resolved roles become per-task
// profile overrides (§4), the only channel the task contract has for the
// model a task runs; new roles become proposal entries the added tasks may
// reference. An empty document returns the plan unchanged.
func ApplyEdits(edit *EditSet, input *ProposalInput, catalog []Role, accounts AccountResolver) (*ProposalInput, error) {
	edited := cloneProposalInput(input)
	resolved := resolvedRoles(input, catalog)
	profiles, newRoles, err := ValidateRoleEdits(edit.Roles, resolved)
	if err != nil {
		return nil, err
	}
	edited.Roles = append(edited.Roles, newRoles...)
	if edit.TeamBudget != nil {
		if err := ValidateTeamBudget(edit.TeamBudget); err != nil {
			return nil, err
		}
		b := *edit.TeamBudget
		edited.Budget = &b
	}
	if err := applyBudgetEdits(edit.TaskBudgets, edited); err != nil {
		return nil, err
	}
	applyTaskRemovals(edit.RemoveTasks, edited)
	edited.Tasks = append(edited.Tasks, cloneTasks(edit.AddTasks)...)
	if edit.Base != nil {
		edited.Base = *edit.Base
	}
	if err := applyWorkItemEdits(edit, edited); err != nil {
		return nil, err
	}
	if err := applyRepoEdits(edit.TaskRepos, edited); err != nil {
		return nil, err
	}
	applyProfileOverrides(profiles, edited)
	if err := applyAccountAssignments(edit.Accounts, accounts, resolved, profiles, newRoles, edited); err != nil {
		return nil, err
	}
	return edited, nil
}

// resolvedRoles returns the roles the plan resolves to (catalog definitions
// win over proposed entries of the same name, §5.2).
func resolvedRoles(input *ProposalInput, catalog []Role) map[string]Role {
	resolved := make(map[string]Role, len(input.Roles)+len(catalog))
	for i := range catalog {
		resolved[catalog[i].Name] = catalog[i]
	}
	for i := range input.Roles {
		p := &input.Roles[i]
		if _, known := resolved[p.Name]; !known {
			resolved[p.Name] = Role{Name: p.Name, Vendor: p.Vendor, Model: p.Model, Effort: p.Effort, Permission: p.Permission, Checks: p.Checks}
		}
	}
	return resolved
}

// ValidateRoleEdits validates role edits against the roles the plan (or the
// decided team) already resolved and returns the per-role profile override
// each task of the role receives, plus the proposal entries of new roles the
// added tasks may reference. A resolved role may change vendor, model and
// effort only (§5.3, F11.2b); the amend path uses the same checks against the
// decided plan.
func ValidateRoleEdits(edits []RoleEdit, resolved map[string]Role) (map[string]ProfileOverride, []ProposedRole, error) {
	profiles := make(map[string]ProfileOverride, len(edits))
	var newRoles []ProposedRole
	for i := range edits {
		e := &edits[i]
		if e.ClearEffort && e.Effort != "" {
			return nil, nil, &ValidationError{Field: "edits.roles.clear_effort", Detail: "clear_effort cannot be combined with an effort", Reason: ErrInvalidCatalog}
		}
		if known, existing := resolved[e.Name]; existing {
			override, err := editResolvedRole(e, &known)
			if err != nil {
				return nil, nil, err
			}
			profiles[e.Name] = override
			continue
		}
		newRole, err := editNewRole(e)
		if err != nil {
			return nil, nil, err
		}
		newRoles = append(newRoles, newRole)
	}
	return profiles, newRoles, nil
}

// editResolvedRole validates one edit of a role the plan already resolved:
// the permission is not editable, and blank fields keep the resolved profile.
func editResolvedRole(e *RoleEdit, known *Role) (ProfileOverride, error) {
	if e.Permission != "" && e.Permission != known.Permission {
		return ProfileOverride{}, &ValidationError{Field: "edits.roles.permission", Detail: "role " + e.Name + " keeps its resolved permission", Reason: ErrPermissionImmutable}
	}
	vendor, model := known.Vendor, known.Model
	if e.Vendor != "" {
		if !IsValidVendor(e.Vendor) {
			return ProfileOverride{}, &ValidationError{Field: "edits.roles.vendor", Detail: string(e.Vendor), Reason: ErrInvalidCatalog}
		}
		vendor = e.Vendor
	}
	if e.Model != "" {
		if err := ValidateModelName("edits.roles.model", e.Model); err != nil {
			return ProfileOverride{}, err
		}
		model = e.Model
	}
	effort, err := editedEffort(e, known.Effort)
	if err != nil {
		return ProfileOverride{}, err
	}
	return ProfileOverride{Vendor: vendor, Model: model, Effort: effort, ClearEffort: e.ClearEffort}, nil
}

// editedEffort resolves the effort of a role edit: a clear wins over the
// resolved role's effort (ValidateRoleEdits refused the combination).
func editedEffort(e *RoleEdit, resolved Effort) (Effort, error) {
	if e.ClearEffort {
		return "", nil
	}
	if e.Effort == "" {
		return resolved, nil
	}
	if !IsValidEffort(e.Effort) {
		return "", &ValidationError{Field: "edits.roles.effort", Detail: string(e.Effort), Reason: ErrInvalidCatalog}
	}
	return e.Effort, nil
}

// editNewRole validates one edit that names a role the plan does not have:
// it proposes the role, so it needs vendor and permission like a proposal
// entry.
func editNewRole(e *RoleEdit) (ProposedRole, error) {
	if err := validateRoleIdentifier("edits.roles.name", e.Name); err != nil {
		return ProposedRole{}, err
	}
	role := Role{Name: e.Name, Vendor: e.Vendor, Model: e.Model, Effort: e.Effort, Permission: e.Permission}
	if err := ValidateRole(&role); err != nil {
		return ProposedRole{}, err
	}
	return ProposedRole{Name: e.Name, Vendor: e.Vendor, Model: e.Model, Effort: e.Effort, Permission: e.Permission}, nil
}

// applyBudgetEdits replaces the budget of tasks that exist in the edited plan.
func applyBudgetEdits(edits []TaskBudgetEdit, edited *ProposalInput) error {
	for i := range edits {
		e := &edits[i]
		if e.TaskID == "" {
			return &ValidationError{Field: "edits.task_budgets.task_id", Detail: detailTaskIDRequired, Reason: ErrInvalidSpec}
		}
		target := findTask(edited, e.TaskID)
		if target == nil {
			return &ValidationError{Field: "edits.task_budgets.task_id", Detail: "task " + e.TaskID + " is not in the plan", Reason: ErrMissingDependency}
		}
		b := e.Budget
		target.Budget = &b
	}
	return nil
}

// applyWorkItemEdits applies the TH-12 edits: the team-level list is replaced
// wholesale (nil leaves it unchanged, so a document without the field keeps
// the proposed items), and each task edit sets or clears that task's item.
// A task edit that names a task the edited plan does not have is refused.
func applyWorkItemEdits(edit *EditSet, edited *ProposalInput) error {
	if edit.WorkItems != nil {
		keys := make([]string, len(edit.WorkItems))
		copy(keys, edit.WorkItems)
		edited.WorkItems = keys
	}
	for i := range edit.TaskWorkItems {
		e := &edit.TaskWorkItems[i]
		target := findTask(edited, e.TaskID)
		if target == nil {
			return &ValidationError{Field: "edits.task_work_items.task_id", Detail: "task " + e.TaskID + " is not in the plan", Reason: ErrMissingDependency}
		}
		target.WorkItem = e.WorkItem
	}
	return nil
}

// applyRepoEdits sets the repository of each named task; a task the edited plan
// does not have is refused. The host checks the names against the repositories
// it found before the plan is accepted.
func applyRepoEdits(edits []TaskRepoEdit, edited *ProposalInput) error {
	for i := range edits {
		target := findTask(edited, edits[i].TaskID)
		if target == nil {
			return &ValidationError{Field: "edits.task_repos.task_id", Detail: "task " + edits[i].TaskID + " is not in the plan", Reason: ErrMissingDependency}
		}
		target.Repo = edits[i].Repo
	}
	return nil
}

// applyTaskRemovals drops the named tasks; a removal that orphans a parent or
// depends_on reference is refused later by the plan re-validation.
func applyTaskRemovals(remove []string, edited *ProposalInput) {
	if len(remove) == 0 {
		return
	}
	drop := make(map[string]struct{}, len(remove))
	for _, id := range remove {
		drop[id] = struct{}{}
	}
	tasks := make([]ProposedTask, 0, len(edited.Tasks))
	for i := range edited.Tasks {
		if _, gone := drop[edited.Tasks[i].ID]; !gone {
			tasks = append(tasks, edited.Tasks[i])
		}
	}
	edited.Tasks = tasks
}

// applyProfileOverrides writes the edited role profiles onto every surviving
// task of the role (§4: the profile override is the task's model).
func applyProfileOverrides(profiles map[string]ProfileOverride, edited *ProposalInput) {
	if len(profiles) == 0 {
		return
	}
	for i := range edited.Tasks {
		p, ok := profiles[edited.Tasks[i].Role]
		if !ok {
			continue
		}
		override := p
		edited.Tasks[i].Profile = &override
	}
}

func cloneProposalInput(in *ProposalInput) *ProposalInput {
	out := &ProposalInput{
		Title: in.Title, Brief: in.Brief, Roles: cloneRoles(in.Roles), Tasks: cloneTasks(in.Tasks),
		Base: in.Base, ContextFiles: append([]string(nil), in.ContextFiles...),
	}
	if in.Budget != nil {
		b := *in.Budget
		out.Budget = &b
	}
	if in.WorkItems != nil {
		out.WorkItems = append([]string{}, in.WorkItems...)
	}
	return out
}

func cloneRoles(in []ProposedRole) []ProposedRole {
	out := make([]ProposedRole, len(in))
	copy(out, in)
	for i := range out {
		out[i].Checks = append([]string{}, in[i].Checks...)
	}
	return out
}

// cloneTasks copies the tasks, keeping an empty write_scope non-nil: the §4
// contract reads an empty slice as read-only, and nil is invalid.
func cloneTasks(in []ProposedTask) []ProposedTask {
	out := make([]ProposedTask, len(in))
	copy(out, in)
	for i := range out {
		out[i].WriteScope = append([]string{}, in[i].WriteScope...)
		out[i].DependsOn = append([]string{}, in[i].DependsOn...)
		out[i].Checks = append([]string{}, in[i].Checks...)
		if in[i].Profile != nil {
			p := *in[i].Profile
			out[i].Profile = &p
		}
		if in[i].Budget != nil {
			b := *in[i].Budget
			out[i].Budget = &b
		}
	}
	return out
}

func findTask(in *ProposalInput, id string) *ProposedTask {
	for i := range in.Tasks {
		if in.Tasks[i].ID == id {
			return &in.Tasks[i]
		}
	}
	return nil
}
