package teams

import (
	"bytes"
	"encoding/json"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// The edit document as the host writes it. The field order is the contract
// every client has produced since the card first sent one, so a document is
// the same bytes for the same edit; EditSet is what the host reads it back as.
type docRole struct {
	Name        string `json:"name"`
	Model       string `json:"model,omitempty"`
	Effort      string `json:"effort,omitempty"`
	ClearEffort bool   `json:"clear_effort,omitempty"`
}

type docAdded struct {
	ID           string   `json:"id"`
	ParentTaskID string   `json:"parent_task_id"`
	TeamRole     string   `json:"team_role"`
	Role         string   `json:"role"`
	Goal         string   `json:"goal"`
	WriteScope   []string `json:"write_scope"`
	Deliverable  string   `json:"deliverable"`
	Repo         string   `json:"repo,omitempty"`
}

type docBudget struct {
	MaxAgents          int `json:"max_agents,omitempty"`
	MaxDurationSeconds int `json:"max_duration_seconds,omitempty"`
}

type docWorkItem struct {
	TaskID   string `json:"task_id"`
	WorkItem string `json:"work_item,omitempty"`
}

type document struct {
	Version       int            `json:"version"`
	Roles         []docRole      `json:"roles,omitempty"`
	RemoveTasks   []string       `json:"remove_tasks,omitempty"`
	AddTasks      []docAdded     `json:"add_tasks,omitempty"`
	TeamBudget    *docBudget     `json:"team_budget,omitempty"`
	WorkItems     *[]string      `json:"work_items,omitempty"`
	TaskWorkItems []docWorkItem  `json:"task_work_items,omitempty"`
	TaskRepos     []TaskRepoEdit `json:"task_repos,omitempty"`
	Base          *string        `json:"base,omitempty"`
}

// ProposalEdits is the outcome of reading edits against a proposal.
type ProposalEdits struct {
	// Document is the edit document as JSON; {"version":1} when nothing changed.
	Document string
	// Changed says something differs from the proposal.
	Changed bool
	// Problem is the first refusal that keeps the edits from being sent, nil
	// when they can be; it carries a stable code.
	Problem error
}

func (r *resolved) document() document {
	doc := document{Version: EditSetVersion, Roles: r.docRoles(), RemoveTasks: r.removed, TaskRepos: taskRepoEdits(r.taskRepos)}
	for _, a := range r.added {
		doc.AddTasks = append(doc.AddTasks, docAdded{
			ID: a.id, ParentTaskID: r.lead, TeamRole: string(RoleMember), Role: a.role, Goal: a.goal,
			WriteScope: []string{}, Deliverable: string(DeliverableReport), Repo: a.repo,
		})
	}
	if r.budgetChanged {
		doc.TeamBudget = &docBudget{MaxAgents: r.maxAgents, MaxDurationSeconds: r.maxDuration}
	}
	if r.workItemsChanged {
		keys := append([]string{}, r.workItems...)
		doc.WorkItems = &keys
	}
	for _, c := range r.taskWorkItems {
		doc.TaskWorkItems = append(doc.TaskWorkItems, docWorkItem(c))
	}
	if r.baseChanged {
		base := r.baseBranch
		doc.Base = &base
	}
	return doc
}

// docRoles lists the roles whose model or effort changed. A role whose model
// was emptied is left out: the edits are refused with a problem instead.
func (r *resolved) docRoles() []docRole {
	var out []docRole
	for i := range r.roles {
		s := &r.roles[i]
		if (!s.modelChanged && !s.effortChanged) || (s.modelChanged && s.model == "") {
			continue
		}
		role := docRole{Name: s.name}
		if s.modelChanged {
			role.Model = s.model
		}
		if s.effortChanged {
			role.Effort, role.ClearEffort = s.effort, s.effort == ""
		}
		out = append(out, role)
	}
	return out
}

func taskRepoEdits(in []TaskRepoChoice) []TaskRepoEdit {
	out := make([]TaskRepoEdit, 0, len(in))
	for _, c := range in {
		out = append(out, TaskRepoEdit(c))
	}
	return out
}

// encodeDocument writes the document the way a browser's JSON.stringify does
// for these fields: no HTML escaping and no trailing newline.
func encodeDocument(doc *document) (string, error) {
	var buf bytes.Buffer
	enc := json.NewEncoder(&buf)
	enc.SetEscapeHTML(false)
	if err := enc.Encode(doc); err != nil {
		return "", errcode.Wrap(errcode.Internal, "encode the edit document", err)
	}
	return rawLineSeparators(string(bytes.TrimRight(buf.Bytes(), "\n"))), nil
}

// rawLineSeparators writes U+2028 and U+2029 as themselves: Go escapes them
// where JSON.stringify does not. A backslash before the escape is part of an
// escaped backslash, so it is left alone.
func rawLineSeparators(text string) string {
	var out strings.Builder
	for i := 0; i < len(text); i++ {
		if text[i] == '\\' && i+1 < len(text) {
			if text[i+1] == 'u' && (strings.HasPrefix(text[i+2:], "2028") || strings.HasPrefix(text[i+2:], "2029")) {
				out.WriteString(map[string]string{"2028": "\u2028", "2029": "\u2029"}[text[i+2:i+6]])
				i += 5
				continue
			}
			out.WriteByte('\\')
			i++
		}
		out.WriteByte(text[i])
	}
	return out.String()
}

// BuildProposalEdits reads the owner's edits against the proposal and builds
// the versioned edit document the decision answer carries. A hard refusal (an
// edit naming something the proposal does not have, a value that is not
// acceptable) is returned as the error; a refusal the card shows beside its
// draft is in ProposalEdits.Problem. facts may be nil.
func BuildProposalEdits(base *DraftBase, edits *DraftEdits, facts *DraftFacts) (*ProposalEdits, error) {
	r, err := resolveDraft(base, edits, facts)
	if err != nil {
		return nil, err
	}
	return r.edits()
}

func (r *resolved) edits() (*ProposalEdits, error) {
	doc := r.document()
	text, err := encodeDocument(&doc)
	if err != nil {
		return nil, err
	}
	out := &ProposalEdits{Document: text, Changed: r.changed(), Problem: r.problem}
	if out.Changed && len(text) > MaxEditSetBytes && out.Problem == nil {
		out.Problem = refuse(errcode.TasksProposalTooLarge, "The edits are too large to send.")
	}
	return out, nil
}
