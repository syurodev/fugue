package teams

import (
	"slices"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// EditsFromDocument reads an edit document back as the typed edits that build
// it. Only what BuildProposalEdits writes is accepted: a document that edits
// more (a new role, a vendor, an account, a task budget) is refused, so the
// round trip edits -> document -> edits stays exact. Agents the document adds
// keep no id: the host names them again, in order.
func EditsFromDocument(raw []byte) (*DraftEdits, error) {
	set, err := DecodeEditSet(raw)
	if err != nil {
		return nil, refuse(errcode.TasksProposalValueInvalid, "the edit document does not match the contract")
	}
	roles, err := roleChoicesOf(set)
	if err != nil {
		return nil, err
	}
	out := &DraftEdits{Roles: roles, Removed: slices.Clone(set.RemoveTasks), WorkItemsSet: set.WorkItems != nil, WorkItems: slices.Clone(set.WorkItems), Base: set.Base}
	for i := range set.AddTasks {
		t := &set.AddTasks[i]
		out.Added = append(out.Added, AddedAgent{Role: t.Role, Goal: t.Goal, Repo: t.Repo})
	}
	if b := set.TeamBudget; b != nil {
		agents, seconds := b.MaxAgents, int(b.MaxDurationSeconds)
		out.MaxAgents, out.MaxDurationSeconds = &agents, &seconds
	}
	for i := range set.TaskWorkItems {
		out.TaskWorkItems = append(out.TaskWorkItems, TaskWorkItemChoice{TaskID: set.TaskWorkItems[i].TaskID, WorkItem: set.TaskWorkItems[i].WorkItem})
	}
	for i := range set.TaskRepos {
		out.TaskRepos = append(out.TaskRepos, TaskRepoChoice(set.TaskRepos[i]))
	}
	return out, nil
}

// roleChoicesOf reads the role edits of a document, refusing the parts the
// card never writes: a vendor, a permission, task budgets and accounts.
func roleChoicesOf(set *EditSet) ([]RoleChoice, error) {
	if len(set.TaskBudgets) > 0 || len(set.Accounts) > 0 {
		return nil, refuse(errcode.TasksProposalValueInvalid, "the edit document carries edits the card does not make")
	}
	var out []RoleChoice
	for i := range set.Roles {
		e := &set.Roles[i]
		if e.Vendor != "" || e.Permission != "" {
			return nil, refuse(errcode.TasksProposalValueInvalid, "the edit document carries edits the card does not make")
		}
		c := RoleChoice{Name: e.Name}
		if e.Model != "" {
			c.Model = &e.Model
		}
		if e.ClearEffort || e.Effort != "" {
			effort := string(e.Effort)
			c.Effort = &effort
		}
		out = append(out, c)
	}
	return out, nil
}

// VerifyDocument is a round trip through the strict decoder: the document
// reads back as edits that build the same document. It is a consistency check
// of the builder, not a guarantee that the answer path will accept the
// document (that path also checks the plan, the catalog and the accounts).
func VerifyDocument(base *DraftBase, facts *DraftFacts, document string) error {
	edits, err := EditsFromDocument([]byte(document))
	if err != nil {
		return err
	}
	again, err := BuildProposalEdits(base, edits, facts)
	if err != nil {
		return err
	}
	if again.Document != document {
		return errcode.New(errcode.Internal, "the edit document does not read back as the same edit")
	}
	return nil
}
