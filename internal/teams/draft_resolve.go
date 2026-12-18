package teams

import (
	"fmt"
	"regexp"
	"slices"
	"strconv"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

const (
	// NoteMaxBytes bounds the note that travels with work solo and reject.
	NoteMaxBytes = 4 * 1024
)

var (
	jiraKeyPattern  = regexp.MustCompile(`^[A-Z][A-Z0-9_]{1,9}-[1-9][0-9]{0,6}$`)
	localKeyPattern = regexp.MustCompile(`^[A-Z][A-Z0-9]{0,5}-[1-9][0-9]{0,6}$`)
)

type roleState struct {
	name          string
	vendor        string
	origModel     string
	origEffort    string
	model         string
	effort        string
	note          string
	modelChanged  bool
	effortChanged bool
}

type addedTask struct {
	id   string
	role string
	goal string
	repo string
}

// resolved is the proposal with the owner's edits applied: effective values
// plus the differences the edit document carries. problem is the first
// refusal the card shows beside the draft (a draft with a problem is still
// drawn); a hard refusal is returned as an error instead.
type resolved struct {
	base             *DraftBase
	lead             string
	roles            []roleState
	removed          []string
	added            []addedTask
	maxAgents        int
	maxDuration      int
	budgetChanged    bool
	workItems        []string
	workItemsChanged bool
	taskWorkItems    []TaskWorkItemChoice
	taskRepos        []TaskRepoChoice
	taskRepo         map[string]string
	taskItem         map[string]string
	baseBranch       string
	baseChanged      bool
	problem          error
}

func (r *resolved) setProblem(err error) {
	if r.problem == nil {
		r.problem = err
	}
}

func refuse(code errcode.Code, format string, args ...any) error {
	return errcode.New(code, fmt.Sprintf(format, args...))
}

// NormalizeWorkItemKey trims and upper-cases a work item key the way the card
// has always entered one.
func NormalizeWorkItemKey(key string) string { return strings.ToUpper(strings.TrimSpace(key)) }

func validWorkItemKey(key string) bool {
	return jiraKeyPattern.MatchString(key) || localKeyPattern.MatchString(key)
}

func (b *DraftBase) task(id string) *DraftTask {
	for i := range b.Tasks {
		if b.Tasks[i].ID == id {
			return &b.Tasks[i]
		}
	}
	return nil
}

func (b *DraftBase) leadID() string {
	for i := range b.Tasks {
		if b.Tasks[i].HierarchyRole == string(RoleLead) {
			return b.Tasks[i].ID
		}
	}
	return ""
}

// resolveDraft applies the edits to the proposal. facts may be nil.
func resolveDraft(base *DraftBase, edits *DraftEdits, facts *DraftFacts) (*resolved, error) {
	if edits == nil {
		edits = &DraftEdits{}
	}
	r := &resolved{base: base, lead: base.leadID(), taskRepo: map[string]string{}, taskItem: map[string]string{}}
	if err := r.resolveRemoved(edits.Removed); err != nil {
		return nil, err
	}
	if err := r.resolveRoles(edits.Roles, facts); err != nil {
		return nil, err
	}
	if err := r.resolveAdded(edits.Added, facts); err != nil {
		return nil, err
	}
	r.resolveBudget(edits)
	if err := r.resolveWorkItems(edits); err != nil {
		return nil, err
	}
	if err := r.resolveRepos(edits.TaskRepos); err != nil {
		return nil, err
	}
	if err := r.resolveBase(edits.Base); err != nil {
		return nil, err
	}
	return r, nil
}

func (r *resolved) isRemoved(id string) bool { return slices.Contains(r.removed, id) }

func (r *resolved) resolveRemoved(ids []string) error {
	seen := map[string]struct{}{}
	for _, id := range ids {
		t := r.base.task(id)
		if t == nil || t.HierarchyRole == string(RoleLead) {
			return refuse(errcode.TasksProposalTaskUnknown, "task %q cannot be removed: it is not an agent of the proposal", id)
		}
		if _, dup := seen[id]; !dup {
			seen[id] = struct{}{}
			r.removed = append(r.removed, id)
		}
	}
	slices.Sort(r.removed)
	return nil
}

// planRoles lists the roles of the plan with the vendor and the proposed
// model and effort of the first task that names each.
func (b *DraftBase) planRoles() []roleState {
	var out []roleState
	for i := range b.Tasks {
		t := &b.Tasks[i]
		if t.CatalogRole == "" || slices.ContainsFunc(out, func(s roleState) bool { return s.name == t.CatalogRole }) {
			continue
		}
		out = append(out, roleState{name: t.CatalogRole, vendor: t.Vendor, origModel: t.Model, origEffort: t.Effort, model: t.Model, effort: t.Effort})
	}
	return out
}

func (r *resolved) resolveRoles(choices []RoleChoice, facts *DraftFacts) error {
	roles := r.base.planRoles()
	picked := map[string]RoleChoice{}
	for _, c := range choices {
		if !slices.ContainsFunc(roles, func(s roleState) bool { return s.name == c.Name }) {
			return refuse(errcode.TasksProposalTaskUnknown, "role %q is not in the proposal", c.Name)
		}
		picked[c.Name] = c
	}
	slices.SortFunc(roles, func(a, b roleState) int { return strings.Compare(a.name, b.name) })
	for i := range roles {
		s := &roles[i]
		c, edited := picked[s.name]
		if edited {
			if err := s.apply(c, facts); err != nil {
				return err
			}
		}
		if s.modelChanged && s.model == "" {
			r.setProblem(refuse(errcode.TasksProposalModelRequired, "Choose a model for %s.", s.name))
		}
	}
	r.roles = roles
	return nil
}

// apply sets one role's model and effort. A new model whose effort levels
// exclude the role's current effort resets it to Auto with a note, unless the
// owner named the effort too.
func (s *roleState) apply(c RoleChoice, facts *DraftFacts) error {
	if c.Model != nil {
		model := strings.TrimSpace(*c.Model)
		if err := ValidateModelName("edits.roles.model", model); err != nil {
			return refuse(errcode.TasksProposalValueInvalid, "the model of %s is not a valid model identifier", s.name)
		}
		s.model = model
	}
	s.modelChanged = s.model != s.origModel
	if c.Effort != nil {
		s.effort = strings.TrimSpace(*c.Effort)
		if s.effort != "" && !IsValidEffort(Effort(s.effort)) {
			return refuse(errcode.TasksProposalValueInvalid, "%q is not an effort level", s.effort)
		}
	} else {
		s.resetUnofferedEffort(facts)
	}
	s.effortChanged = s.effort != s.origEffort
	return nil
}

// resetUnofferedEffort sends a role back to Auto when its new model does not
// offer the effort it had, and says so.
func (s *roleState) resetUnofferedEffort(facts *DraftFacts) {
	if !s.modelChanged || s.effort == "" {
		return
	}
	ids, known := facts.effortIDs(s.vendor, s.model)
	if !known || slices.Contains(ids, s.effort) {
		return
	}
	name := s.model
	if name == "" {
		name = "the vendor default"
	}
	s.note = fmt.Sprintf("%s is not available for %s; effort reset to the default.", s.effort, name)
	s.effort = ""
}

func (r *resolved) resolveAdded(adds []AddedAgent, facts *DraftFacts) error {
	if len(adds) == 0 {
		return nil
	}
	if len(adds) > MaxProposalTasks {
		return refuse(errcode.TasksProposalAddedInvalid, "at most %d agents can be added", MaxProposalTasks)
	}
	if r.lead == "" {
		return refuse(errcode.TasksProposalAddedInvalid, "the proposal has no lead to add an agent under")
	}
	taken := map[string]struct{}{}
	for i := range r.base.Tasks {
		taken[r.base.Tasks[i].ID] = struct{}{}
	}
	n := 0
	for _, a := range adds {
		task, err := r.addedTask(a, facts)
		if err != nil {
			return err
		}
		task.id, n = nextAddedID(taken, n)
		r.added = append(r.added, task)
	}
	return nil
}

// nextAddedID names the next added agent: the counter only goes up, and an id
// the proposal already uses is skipped.
func nextAddedID(taken map[string]struct{}, n int) (string, int) {
	for {
		n++
		id := "added-" + strconv.Itoa(n)
		if _, used := taken[id]; !used {
			return id, n
		}
	}
}

// addedTask checks one added agent: it needs a role the plan or the catalog
// knows and a goal, and under a root that is not a repository a listed repository.
func (r *resolved) addedTask(a AddedAgent, facts *DraftFacts) (addedTask, error) {
	role, goal := strings.TrimSpace(a.Role), strings.TrimSpace(a.Goal)
	if role == "" || goal == "" {
		return addedTask{}, refuse(errcode.TasksProposalAddedInvalid, "an added agent needs a role and a goal")
	}
	if !r.roleKnown(role, facts) {
		return addedTask{}, refuse(errcode.TasksProposalAddedInvalid, "role %q is neither in the proposal nor in the role catalog", role)
	}
	task := addedTask{role: role, goal: goal}
	if r.base.RepoRequired {
		if !slices.Contains(r.base.Repos, a.Repo) {
			return addedTask{}, refuse(errcode.TasksProposalRepoInvalid, "an added agent needs a repository the host listed")
		}
		task.repo = a.Repo
	}
	return task, nil
}

// roleKnown reports whether an added agent may take the role: a role of the
// plan, or one of the catalog when the catalog is known.
func (r *resolved) roleKnown(role string, facts *DraftFacts) bool {
	if slices.ContainsFunc(r.base.planRoles(), func(s roleState) bool { return s.name == role }) {
		return true
	}
	if facts == nil || facts.CatalogRoles == nil {
		return true
	}
	_, ok := facts.CatalogRoles[role]
	return ok
}

func (r *resolved) resolveBudget(edits *DraftEdits) {
	var orig TeamBudget
	if r.base.Budget != nil {
		orig = *r.base.Budget
	}
	r.maxAgents, r.maxDuration = orig.MaxAgents, int(orig.MaxDurationSeconds)
	if edits.MaxAgents != nil {
		r.maxAgents = *edits.MaxAgents
	}
	if edits.MaxDurationSeconds != nil {
		r.maxDuration = *edits.MaxDurationSeconds
	}
	if r.maxAgents < 0 || r.maxAgents > MaxTeamBudgetAgents || r.maxDuration < 0 || r.maxDuration > MaxTeamBudgetDurationSeconds {
		r.setProblem(refuse(errcode.TasksProposalBudgetInvalid, "Max agents is 0–64 and the deadline 0–604800 seconds."))
		r.maxAgents, r.maxDuration = orig.MaxAgents, int(orig.MaxDurationSeconds)
		return
	}
	r.budgetChanged = r.maxAgents != orig.MaxAgents || r.maxDuration != int(orig.MaxDurationSeconds)
}

func (r *resolved) resolveWorkItems(edits *DraftEdits) error {
	if edits.WorkItemsSet {
		keys, err := teamItemKeys(edits.WorkItems)
		if err != nil {
			return err
		}
		r.workItems, r.workItemsChanged = keys, !slices.Equal(keys, r.base.WorkItems)
	}
	chosen := map[string]string{}
	for _, c := range edits.TaskWorkItems {
		if r.base.task(c.TaskID) == nil {
			return refuse(errcode.TasksProposalTaskUnknown, "task %q is not in the proposal", c.TaskID)
		}
		key := NormalizeWorkItemKey(c.WorkItem)
		if key != "" && !validWorkItemKey(key) {
			return refuse(errcode.TasksProposalValueInvalid, "%q is not a work item key", c.WorkItem)
		}
		chosen[c.TaskID] = key
	}
	for _, id := range sortedKeys(chosen) {
		if r.isRemoved(id) || chosen[id] == r.base.task(id).WorkItem {
			continue
		}
		r.taskItem[id] = chosen[id]
		r.taskWorkItems = append(r.taskWorkItems, TaskWorkItemChoice{TaskID: id, WorkItem: chosen[id]})
	}
	return nil
}

// teamItemKeys normalizes the team's whole work item list and refuses a key
// that is not one, a repeat or too many.
func teamItemKeys(in []string) ([]string, error) {
	keys := make([]string, 0, len(in))
	for _, k := range in {
		key := NormalizeWorkItemKey(k)
		if !validWorkItemKey(key) {
			return nil, refuse(errcode.TasksProposalValueInvalid, "%q is not a work item key", k)
		}
		keys = append(keys, key)
	}
	if err := validateWorkItemKeys("edits.work_items", keys); err != nil {
		return nil, refuse(errcode.TasksProposalValueInvalid, "the team work items are repeated or too many")
	}
	return keys, nil
}

func (r *resolved) resolveRepos(choices []TaskRepoChoice) error {
	chosen := map[string]string{}
	for _, c := range choices {
		t := r.base.task(c.TaskID)
		if t == nil || t.HierarchyRole == string(RoleLead) {
			return refuse(errcode.TasksProposalTaskUnknown, "task %q is not an agent of the proposal", c.TaskID)
		}
		if c.Repo != t.Repo && (!r.base.RepoRequired || !slices.Contains(r.base.Repos, c.Repo)) {
			return refuse(errcode.TasksProposalRepoInvalid, "task %q cannot work in a repository the host did not list", c.TaskID)
		}
		chosen[c.TaskID] = c.Repo
	}
	for _, id := range sortedKeys(chosen) {
		if r.isRemoved(id) || chosen[id] == "" || chosen[id] == r.base.task(id).Repo {
			continue
		}
		r.taskRepo[id] = chosen[id]
		r.taskRepos = append(r.taskRepos, TaskRepoChoice{TaskID: id, Repo: chosen[id]})
	}
	return nil
}

func (r *resolved) resolveBase(base *string) error {
	r.baseBranch = r.base.Base
	if base == nil {
		return nil
	}
	if *base != r.base.Base && *base != "" && len(r.base.BaseBranches) > 0 && !slices.Contains(r.base.BaseBranches, *base) {
		return refuse(errcode.TasksProposalValueInvalid, "%q is not a branch the host listed as a base", *base)
	}
	r.baseBranch, r.baseChanged = *base, *base != r.base.Base
	return nil
}

// repoOf is the repository a kept task will work in: the owner's pick, else the proposal's.
func (r *resolved) repoOf(t *DraftTask) string {
	if repo, ok := r.taskRepo[t.ID]; ok {
		return repo
	}
	return t.Repo
}

// missingRepos are the plan-local ids of the agents that would start without
// a repository under a root that needs one.
func (r *resolved) missingRepos() []string {
	if !r.base.RepoRequired {
		return nil
	}
	var missing []string
	for i := range r.base.Tasks {
		t := &r.base.Tasks[i]
		if t.HierarchyRole != string(RoleLead) && !r.isRemoved(t.ID) && r.repoOf(t) == "" {
			missing = append(missing, t.ID)
		}
	}
	return missing
}

func (r *resolved) changed() bool {
	roleEdits := slices.ContainsFunc(r.roles, func(s roleState) bool { return s.modelChanged || s.effortChanged })
	return roleEdits || len(r.removed)+len(r.added)+len(r.taskWorkItems)+len(r.taskRepos) > 0 ||
		r.budgetChanged || r.workItemsChanged || r.baseChanged
}

func sortedKeys(m map[string]string) []string {
	keys := make([]string, 0, len(m))
	for k := range m {
		keys = append(keys, k)
	}
	slices.Sort(keys)
	return keys
}

var trailingDraftScope = regexp.MustCompile(`(/?\*{1,2})+$`)

func trimDraftScope(scope string) string {
	return strings.TrimRight(trailingDraftScope.ReplaceAllString(scope, ""), "/")
}

// draftScope is a write scope with its trailing wildcards cut, trimmed once.
type draftScope struct {
	empty   bool // the scope as written was empty
	trimmed string
}

func trimDraftScopes(scopes []string) []draftScope {
	out := make([]draftScope, len(scopes))
	for i, sc := range scopes {
		out[i] = draftScope{empty: sc == "", trimmed: trimDraftScope(sc)}
	}
	return out
}

// scopeSetsOverlap reports whether any scope of a overlaps any of b, stopping
// at the first.
func scopeSetsOverlap(a, b []draftScope) bool {
	for _, x := range a {
		for _, y := range b {
			if trimmedScopesOverlap(x, y) {
				return true
			}
		}
	}
	return false
}

// trimmedScopesOverlap: equal, or one a directory prefix of the other; a bare
// "*" (trimmed to nothing) covers everything.
func trimmedScopesOverlap(a, b draftScope) bool {
	if a.trimmed == "" || b.trimmed == "" {
		return !a.empty && !b.empty
	}
	return a.trimmed == b.trimmed || strings.HasPrefix(a.trimmed, b.trimmed+"/") || strings.HasPrefix(b.trimmed, a.trimmed+"/")
}

// draftScopesOverlap compares two write scopes as written.
func draftScopesOverlap(a, b string) bool {
	return trimmedScopesOverlap(trimDraftScopes([]string{a})[0], trimDraftScopes([]string{b})[0])
}
