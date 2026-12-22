package app

// The role changes of an amendment (§5.4). They are computed once, against
// the roles in force, and the card, the sealed payload and the re-sealed task
// specs are all built from that one result, so what the user reads is what
// applies.

import (
	"context"
	"slices"
	"strconv"
	"strings"
	"unicode"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/interaction"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/teams"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// roleChange is one role before and after an amendment.
type roleChange struct{ from, to decidedRole }

// roleChanges validates the role edits against the roles in force and returns
// those that change something. A role the team does not have, and a role
// named twice, are refused.
func roleChanges(edits []teams.RoleEdit, decided []decidedRole) ([]roleChange, error) {
	resolved := make(map[string]teams.Role, len(decided))
	for i := range decided {
		r := &decided[i]
		resolved[r.Name] = teams.Role{Name: r.Name, Vendor: teams.Vendor(r.Vendor), Model: r.Model, Effort: teams.Effort(r.Effort), Permission: teams.Permission(r.Permission)}
	}
	profiles, newRoles, err := teams.ValidateRoleEdits(edits, resolved)
	if err != nil {
		return nil, errcode.Wrap(errcode.CodeOf(err), "the amendment does not apply", err)
	}
	if len(newRoles) > 0 {
		return nil, errcode.New(errcode.InvalidArgument, "a new role is added with add_roles")
	}
	seen := make(map[string]struct{}, len(edits))
	var out []roleChange
	for i := range edits {
		name := edits[i].Name
		if _, dup := seen[name]; dup {
			return nil, errcode.New(errcode.InvalidArgument, "the amendment names a role twice")
		}
		seen[name] = struct{}{}
		from := decided[slices.IndexFunc(decided, func(r decidedRole) bool { return r.Name == name })]
		to, p := from, profiles[name]
		to.Vendor, to.Model, to.Effort = string(p.Vendor), p.Model, string(p.Effort)
		if to != from {
			out = append(out, roleChange{from: from, to: to})
		}
	}
	return out, nil
}

// profileOver writes the changed fields over a task's sealed profile, keeping
// what the change does not name. A new vendor replaces the whole profile: the
// pinned account belongs to the old one.
func (c *roleChange) profileOver(prior *teams.ProfileOverride) *teams.ProfileOverride {
	var p teams.ProfileOverride
	if prior != nil {
		p = *prior
	}
	vendorChanged := c.from.Vendor != c.to.Vendor
	if vendorChanged {
		p.Vendor, p.Account = teams.Vendor(c.to.Vendor), ""
	}
	if vendorChanged || c.from.Model != c.to.Model {
		p.Model = c.to.Model
	}
	if vendorChanged || c.from.Effort != c.to.Effort {
		p.Effort, p.ClearEffort = teams.Effort(c.to.Effort), c.to.Effort == ""
	}
	return &p
}

// checkPendingAmend re-checks a pending amendment against the current team and
// returns the roles in force. An approval whose card no longer describes what
// would apply, because those roles changed while it was pending, is refused.
func (s *TeamProposalService) checkPendingAmend(ctx context.Context, rec *vendorstore.TeamRecord, pending *pendingAmend) ([]decidedRole, error) {
	decided, err := s.decidedRoles(ctx, rec.TeamID)
	if err != nil {
		return nil, err
	}
	if len(pending.args.Roles) > 0 {
		now, changeErr := roleChanges(pending.args.Roles, decided)
		if changeErr != nil {
			return nil, changeErr
		}
		if !slices.Equal(now, pending.roles) {
			return nil, errcode.New(errcode.FailedPrecondition, "the team's roles changed since this card was made; reject it")
		}
	}
	return decided, s.validateAmendAdditions(ctx, rec, pending.args, decided)
}

// maxCardSpaceRun bounds the spaces in a row a card line may hold: a longer
// run pushes what follows it out of sight.
const maxCardSpaceRun = 8

// amendCardBody renders the card body. It is never cut: an amendment that does
// not fit is refused, so no line can be pushed out of sight. Every value comes
// from untrusted lead input, so a line that is not plain printable text (a
// line break, a control or a bidirectional character, or a long run of spaces)
// refuses it too.
func amendCardBody(args *AmendArgs, changes []roleChange) (string, error) {
	lines := amendCardLines(args, changes)
	padding := strings.Repeat(" ", maxCardSpaceRun+1)
	for _, line := range lines {
		if strings.Contains(line, padding) {
			return "", errcode.New(errcode.InvalidArgument, "an amendment value holds a long run of spaces an approval card cannot show")
		}
		if !utf8.ValidString(line) || strings.ContainsFunc(line, func(r rune) bool { return !unicode.IsPrint(r) }) {
			return "", errcode.New(errcode.InvalidArgument, "an amendment value contains characters an approval card cannot show")
		}
	}
	body := strings.Join(lines, "\n")
	// The inbox escapes hidden characters and cuts what outgrows its limit, so
	// the body must pass that unchanged.
	shown, hidden, rtl, cut := escapeText(body, interaction.MaxPromptBytes, true)
	if cut {
		return "", errcode.New(errcode.InvalidArgument, "the amendment does not fit one approval card; split it, and send the next part "+
			"only after the user has decided on this one, because a second card replaces the first")
	}
	if hidden || rtl || shown != body {
		return "", errcode.New(errcode.InvalidArgument, "an amendment value contains characters an approval card cannot show")
	}
	return body, nil
}

// amendCardLines lists everything an approval applies, except the goal and
// context text of added tasks, which stays in the sealed specs (§13).
func amendCardLines(args *AmendArgs, changes []roleChange) []string {
	lines := []string{"amendment"}
	for i := range changes {
		lines = append(lines, roleChangeLines(&changes[i])...)
	}
	if len(changes) > 0 {
		lines = append(lines, "role changes reach sessions started after approval")
	}
	for i := range args.AddRoles {
		r := &args.AddRoles[i]
		lines = append(lines, "+ role "+r.Name+" (vendor "+string(r.Vendor)+", model "+cardModel(r.Model)+
			", effort "+cardEffort(string(r.Effort))+", permission "+string(r.Permission)+")")
	}
	for i := range args.AddTasks {
		lines = append(lines, addedTaskLines(&args.AddTasks[i])...)
	}
	lines = append(lines, "agents: +"+strconv.Itoa(len(args.AddTasks)))
	if line := formatTeamBudgetLine(args.Budget); line != "" {
		lines = append(lines, line)
	}
	for i := range args.TaskBudgets {
		lines = append(lines, "budget of task "+args.TaskBudgets[i].TaskID+": "+cardTaskBudget(&args.TaskBudgets[i].Budget))
	}
	for i := range args.FollowUpLimits {
		lines = append(lines, "follow-up limit of the chain of task "+args.FollowUpLimits[i].TaskID+": "+strconv.Itoa(args.FollowUpLimits[i].Limit))
	}
	for _, key := range args.WorkItems {
		lines = append(lines, "+ work item "+key)
	}
	return lines
}

// roleChangeLines renders one line per changed field, old value to new.
func roleChangeLines(c *roleChange) []string {
	var out []string
	add := func(field, from, to string) {
		if from != to {
			out = append(out, "~ role "+c.from.Name+": "+field+" "+from+" -> "+to)
		}
	}
	add("vendor", c.from.Vendor, c.to.Vendor)
	if c.from.Vendor != c.to.Vendor {
		out = append(out, "~ role "+c.from.Name+": any account pinned for its tasks is released")
	}
	add("model", cardModel(c.from.Model), cardModel(c.to.Model))
	add("effort", cardEffort(c.from.Effort), cardEffort(c.to.Effort))
	add("permission", c.from.Permission, c.to.Permission)
	return out
}

// addedTaskLines names what a new task may do: its place in the tree, what it
// may write and every command the host runs at its result gate.
func addedTaskLines(t *teams.ProposedTask) []string {
	line := "+ task " + t.ID + " (role " + t.Role + ", team role " + string(t.TeamRole)
	if t.ParentTaskID != "" {
		line += ", under " + t.ParentTaskID
	}
	line += ", deliverable " + string(t.Deliverable)
	if t.Repo != "" {
		line += ", repo " + t.Repo
	}
	if t.WorkItem != "" {
		line += ", work item " + t.WorkItem
	}
	if t.Budget != nil {
		line += ", " + cardTaskBudget(t.Budget)
	}
	out := []string{line + ")"}
	prefix := "  task " + t.ID
	if len(t.DependsOn) > 0 {
		out = append(out, prefix+" depends on: "+strings.Join(t.DependsOn, ", "))
	}
	if len(t.WriteScope) == 0 {
		out = append(out, prefix+" write scope: none")
	}
	for _, glob := range t.WriteScope {
		out = append(out, prefix+" write scope: "+glob)
	}
	for _, command := range t.Checks {
		out = append(out, prefix+" check command: "+command)
	}
	return out
}

// cardTaskBudget names every limit: a task budget replaces the old one whole.
func cardTaskBudget(b *teams.TaskBudget) string {
	limit := func(v int64) string {
		if v == 0 {
			return "default"
		}
		return strconv.FormatInt(v, 10)
	}
	return "max_turns=" + limit(int64(b.MaxTurns)) + ", max_tokens=" + limit(int64(b.MaxTokens)) +
		", max_duration_seconds=" + limit(b.MaxDurationSeconds)
}

func cardModel(model string) string {
	if model == "" {
		return "default"
	}
	return model
}

func cardEffort(effort string) string {
	if effort == "" {
		return "Auto"
	}
	return effort
}
