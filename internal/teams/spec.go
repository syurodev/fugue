package teams

import (
	"encoding/json"
	"strings"
)

// Deliverable defines the required output artifact of a task (§4).
type Deliverable string

// Deliverable enum values required by TaskSpec (§4).
const (
	DeliverableDiff   Deliverable = "diff"
	DeliverableReport Deliverable = "report"
	DeliverableBoth   Deliverable = "both"
)

const (
	fieldSpecTaskID    = "task.id"
	fieldSpecDependsOn = "spec.depends_on"
)

// IsValidDeliverable reports whether d is a valid deliverable enum value.
func IsValidDeliverable(d Deliverable) bool {
	switch d {
	case DeliverableDiff, DeliverableReport, DeliverableBoth:
		return true
	default:
		return false
	}
}

// ProfileOverride optionally overrides vendor/model/effort for a single task.
type ProfileOverride struct {
	Vendor Vendor `json:"vendor,omitempty"`
	Model  string `json:"model,omitempty"`
	Effort Effort `json:"effort,omitempty"`
	// ClearEffort starts the task with no effort flag (the vendor default)
	// although the role has one; an absent value keeps the role's effort.
	ClearEffort bool `json:"clear_effort,omitempty"`
	// Account pins the vendor account the task runs on (DA-E07); empty lets
	// the host pick.
	Account string `json:"account,omitempty"`
}

// TaskBudget constrains execution limits for a task (§4).
type TaskBudget struct {
	MaxTurns           int   `json:"max_turns,omitempty"`
	MaxTokens          int   `json:"max_tokens,omitempty"`
	MaxDurationSeconds int64 `json:"max_duration_seconds,omitempty"`
}

const (
	// MaxTeamBudgetAgents bounds optional team_budget.max_agents overrides.
	MaxTeamBudgetAgents = MaxProposalTasks
	// MaxTeamBudgetDurationSeconds bounds optional team_budget.max_duration_seconds (7 days).
	MaxTeamBudgetDurationSeconds = 7 * 24 * 3600
	// MaxTaskBudgetTurns bounds optional task_budget.max_turns overrides.
	MaxTaskBudgetTurns = 1000
	// MaxTaskBudgetDurationSeconds bounds optional task_budget.max_duration_seconds (7 days).
	MaxTaskBudgetDurationSeconds = 7 * 24 * 3600
)

// TeamBudget constrains optional team-wide §11 limits on proposal, edit, and
// amend. Zero fields inherit the workspace/host configuration defaults.
type TeamBudget struct {
	MaxAgents          int   `json:"max_agents,omitempty"`
	MaxDurationSeconds int64 `json:"max_duration_seconds,omitempty"`
}

// ValidateTeamBudget checks optional team-level §11 budget bounds.
func ValidateTeamBudget(b *TeamBudget) error {
	if b == nil {
		return nil
	}
	if b.MaxAgents < 0 || b.MaxAgents > MaxTeamBudgetAgents {
		return &ValidationError{Field: "team.budget.max_agents", Detail: "max_agents must be between 0 and 64", Reason: ErrInvalidSpec}
	}
	if b.MaxDurationSeconds < 0 || b.MaxDurationSeconds > MaxTeamBudgetDurationSeconds {
		return &ValidationError{Field: "team.budget.max_duration_seconds", Detail: "max_duration_seconds must be between 0 and 604800", Reason: ErrInvalidSpec}
	}
	return nil
}

// TaskSpec defines the full orchestration task contract (§4).
// Content fields (Goal, Context, WriteScope globs, Checks, OutputSchema) are
// protected payloads under INV-09 and must be stored sealed rather than in metadata columns.
type TaskSpec struct {
	Role         string
	Goal         string
	Context      string
	WriteScope   []string
	Deliverable  Deliverable
	DependsOn    []string
	Checks       []string
	OutputSchema json.RawMessage
	Profile      *ProfileOverride
	Budget       *TaskBudget
	// WorkItem names the task's work item (TH-12): a normalized key, sealed
	// with the spec so the dispatcher can link the task's session on start.
	WorkItem string
	// Repo is the repository the task works in, relative to the workspace
	// root (Q-119); empty means the root.
	Repo string
}

// ProtectedTaskContent extracts only the content fields of TaskSpec that must stay
// outside SQL metadata columns and error messages. Profile and Budget are
// sealed too: an approved edit (OR-E13) or a user-approved amend decides the
// model a task runs, and that decision is part of the sealed spec.
type ProtectedTaskContent struct {
	Goal         string           `json:"goal"`
	Context      string           `json:"context,omitempty"`
	WriteScope   []string         `json:"write_scope"`
	Checks       []string         `json:"checks,omitempty"`
	OutputSchema json.RawMessage  `json:"output_schema,omitempty"`
	Profile      *ProfileOverride `json:"profile,omitempty"`
	Budget       *TaskBudget      `json:"budget,omitempty"`
	// FollowUpOf, FollowUpBy and FollowUpMessage describe a follow-up task
	// (orchestration §5.5): the done task it continues, who asked (agent or
	// user) and the message. The message is model or user text, sealed with
	// the rest of the spec and shown only as data.
	FollowUpOf      string `json:"follow_up_of,omitempty"`
	FollowUpBy      string `json:"follow_up_by,omitempty"`
	FollowUpMessage string `json:"follow_up_message,omitempty"`
	// WorkItem is the normalized work item key the proposal or an approved
	// edit named for this task (TH-12); empty when the task names none.
	WorkItem string `json:"work_item,omitempty"`
	// Repo is the repository the task works in, relative to the workspace
	// root (Q-119, FUG-218). Specs sealed before it existed decode with it
	// empty, which means the root.
	Repo string `json:"repo,omitempty"`
}

// ProtectedContent returns the protected content view of spec for envelope sealing.
func (s *TaskSpec) ProtectedContent() ProtectedTaskContent {
	out := ProtectedTaskContent{
		Goal:       s.Goal,
		Context:    s.Context,
		WriteScope: append([]string{}, s.WriteScope...),
		WorkItem:   s.WorkItem,
		Repo:       s.Repo,
	}
	if len(s.Checks) > 0 {
		out.Checks = append([]string{}, s.Checks...)
	}
	if len(s.OutputSchema) > 0 {
		out.OutputSchema = append(json.RawMessage(nil), s.OutputSchema...)
	}
	if s.Profile != nil {
		p := *s.Profile
		out.Profile = &p
	}
	if s.Budget != nil {
		b := *s.Budget
		out.Budget = &b
	}
	return out
}

// TeamTaskSpec pairs a task identity inside a team with its TaskSpec for graph validation.
type TeamTaskSpec struct {
	ID   string
	Spec TaskSpec
}

// ValidateTaskSpec validates a single task specification against §4 rules.
func ValidateTaskSpec(spec *TaskSpec) error {
	if spec == nil {
		return &ValidationError{Field: "spec", Detail: "spec is required", Reason: ErrInvalidSpec}
	}
	if err := validateRoleIdentifier("spec.role", spec.Role); err != nil {
		return err
	}
	if strings.TrimSpace(spec.Goal) == "" {
		return &ValidationError{Field: "spec.goal", Detail: "goal is required", Reason: ErrInvalidSpec}
	}
	if spec.WriteScope == nil {
		return &ValidationError{Field: "spec.write_scope", Detail: "write_scope must be non-nil (empty slice for read-only)", Reason: ErrInvalidSpec}
	}
	if err := validateStringEntries("spec.write_scope", spec.WriteScope); err != nil {
		return err
	}
	if !IsValidDeliverable(spec.Deliverable) {
		return &ValidationError{Field: "spec.deliverable", Detail: "must be diff, report, or both", Reason: ErrInvalidSpec}
	}
	if err := validateStringEntries("spec.checks", spec.Checks); err != nil {
		return err
	}
	if len(spec.OutputSchema) > 0 && !json.Valid(spec.OutputSchema) {
		return &ValidationError{Field: "spec.output_schema", Detail: "must be valid JSON", Reason: ErrInvalidSpec}
	}
	if strings.ContainsRune(spec.WorkItem, '\x00') {
		return &ValidationError{Field: "spec.work_item", Detail: "work item key must not contain NUL", Reason: ErrInvalidSpec}
	}
	if err := ValidateRepoPath(spec.Repo); err != nil {
		return err
	}
	return validateProfileAndBudget(spec.Profile, spec.Budget)
}

func validateProfileAndBudget(p *ProfileOverride, b *TaskBudget) error {
	if p != nil {
		if err := validateProfileOverride(p); err != nil {
			return err
		}
	}
	return ValidateBudget(b)
}

// ValidateBudget validates a §11 budget: every present value is non-negative
// and within upper bounds. The amend path uses it for budget-only edits.
func ValidateBudget(b *TaskBudget) error {
	if b == nil {
		return nil
	}
	if b.MaxTurns < 0 || b.MaxTokens < 0 || b.MaxDurationSeconds < 0 {
		return &ValidationError{Field: "spec.budget", Detail: "budget values must be non-negative", Reason: ErrInvalidSpec}
	}
	if b.MaxTurns > MaxTaskBudgetTurns {
		return &ValidationError{Field: "spec.budget.max_turns", Detail: "max_turns must be at most 1000", Reason: ErrInvalidSpec}
	}
	if b.MaxDurationSeconds > MaxTaskBudgetDurationSeconds {
		return &ValidationError{Field: "spec.budget.max_duration_seconds", Detail: "max_duration_seconds must be at most 604800", Reason: ErrInvalidSpec}
	}
	return nil
}

func validateProfileOverride(p *ProfileOverride) error {
	if p.Vendor != "" && !IsValidVendor(p.Vendor) {
		return &ValidationError{Field: "spec.profile.vendor", Detail: string(p.Vendor), Reason: ErrInvalidCatalog}
	}
	if p.Model != "" {
		if err := ValidateModelName("spec.profile.model", p.Model); err != nil {
			return err
		}
	}
	if p.Effort != "" && !IsValidEffort(p.Effort) {
		return &ValidationError{Field: "spec.profile.effort", Detail: string(p.Effort), Reason: ErrInvalidCatalog}
	}
	if p.Account != "" {
		return validateAccountID("spec.profile.account", p.Account)
	}
	return nil
}

func validateStringEntries(field string, items []string) error {
	for _, s := range items {
		if strings.TrimSpace(s) == "" || strings.ContainsRune(s, '\x00') {
			return &ValidationError{Field: field, Detail: "entries must be non-empty without NUL", Reason: ErrInvalidSpec}
		}
	}
	return nil
}

// ValidateTeamTaskSpecs validates every task's spec and verifies that all depends_on
// targets exist within the same team and form an acyclic graph (DAG).
func ValidateTeamTaskSpecs(tasks []TeamTaskSpec) error {
	index := make(map[string]*TaskSpec, len(tasks))
	for i := range tasks {
		t := &tasks[i]
		if t.ID == "" {
			return &ValidationError{Field: fieldSpecTaskID, Detail: detailTaskIDRequired, Reason: ErrInvalidSpec}
		}
		if err := validateTaskIdentifier(fieldSpecTaskID, t.ID); err != nil {
			return err
		}
		if _, dup := index[t.ID]; dup {
			return &ValidationError{Field: fieldSpecTaskID, Detail: "duplicate task ID " + t.ID, Reason: ErrInvalidSpec}
		}
		if err := ValidateTaskSpec(&t.Spec); err != nil {
			return err
		}
		index[t.ID] = &t.Spec
	}
	if err := validateDependsOnTargets(tasks, index); err != nil {
		return err
	}
	return detectDependencyCycles(tasks, index)
}

func validateDependsOnTargets(tasks []TeamTaskSpec, index map[string]*TaskSpec) error {
	for i := range tasks {
		t := &tasks[i]
		seen := make(map[string]struct{}, len(t.Spec.DependsOn))
		for _, dep := range t.Spec.DependsOn {
			if dep == "" || dep == t.ID {
				return &ValidationError{Field: fieldSpecDependsOn, Detail: "self or empty dependency in " + t.ID, Reason: ErrCyclicDependency}
			}
			if _, ok := index[dep]; !ok {
				return &ValidationError{Field: fieldSpecDependsOn, Detail: "dependency " + dep + " not in team", Reason: ErrMissingDependency}
			}
			if _, dup := seen[dep]; dup {
				return &ValidationError{Field: fieldSpecDependsOn, Detail: "duplicate dependency " + dep, Reason: ErrInvalidSpec}
			}
			seen[dep] = struct{}{}
		}
	}
	return nil
}

func detectDependencyCycles(tasks []TeamTaskSpec, index map[string]*TaskSpec) error {
	const (
		unvisited = 0
		visiting  = 1
		visited   = 2
	)
	state := make(map[string]int, len(tasks))
	var visit func(id string) error
	visit = func(id string) error {
		switch state[id] {
		case visiting:
			return &ValidationError{Field: fieldSpecDependsOn, Detail: "cycle involving " + id, Reason: ErrCyclicDependency}
		case visited:
			return nil
		}
		state[id] = visiting
		for _, dep := range index[id].DependsOn {
			if err := visit(dep); err != nil {
				return err
			}
		}
		state[id] = visited
		return nil
	}
	for i := range tasks {
		if state[tasks[i].ID] == unvisited {
			if err := visit(tasks[i].ID); err != nil {
				return err
			}
		}
	}
	return nil
}
