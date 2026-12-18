package errcode

// The codes of the team proposal draft and its edit document (FUG-403). The
// host builds and checks the edit document, so a client learns why an edit
// was refused from the code alone.
const (
	TasksProposalNotPending       Code = "tasks.proposal_not_pending"
	TasksProposalChoiceNotOffered Code = "tasks.proposal_choice_not_offered"
	TasksProposalEditsEmpty       Code = "tasks.proposal_edits_empty"
	TasksProposalModelRequired    Code = "tasks.proposal_model_required"
	TasksProposalBudgetInvalid    Code = "tasks.proposal_budget_invalid"
	TasksProposalTaskUnknown      Code = "tasks.proposal_task_unknown"
	TasksProposalRepoInvalid      Code = "tasks.proposal_repo_invalid"
	TasksProposalAddedInvalid     Code = "tasks.proposal_added_invalid"
	TasksProposalValueInvalid     Code = "tasks.proposal_value_invalid"
	TasksProposalTooLarge         Code = "tasks.proposal_too_large"
)

func proposalRegistry() []Entry {
	return []Entry{
		{TasksProposalNotPending, true, "the team is not waiting for a decision, or the request is not its proposal card"},
		{TasksProposalChoiceNotOffered, true, "the card does not offer the chosen decision"},
		{TasksProposalEditsEmpty, true, "approve with edits was chosen and the edits change nothing"},
		{TasksProposalModelRequired, true, "an edited role has no model"},
		{TasksProposalBudgetInvalid, true, "the max agents is outside 0 to 64 or the deadline outside 0 to 604800 seconds"},
		{TasksProposalTaskUnknown, true, "an edit names a task or role the proposal does not have, or edits the lead"},
		{TasksProposalRepoInvalid, true, "a repository is not one the host listed, or an agent still has none under a root that is not a repository"},
		{TasksProposalAddedInvalid, true, "an added agent has no role or goal, or the proposal has no lead to add it under"},
		{TasksProposalValueInvalid, true, "an effort, model, work item key or base branch in the edits is not acceptable"},
		{TasksProposalTooLarge, true, "the edit document exceeds 16 KiB or the note exceeds 4 KiB"},
	}
}
