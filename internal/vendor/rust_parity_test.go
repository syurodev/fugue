package vendor_test

// FUG-617: the vectors the Rust port (core/crates/vendor-contract) is checked
// against: each case is a function name, its arguments (rust_inputs.json) and
// what this host answers. The state machine's cases are generated here.
// Regenerate with -update.

import (
	"encoding/json"
	"flag"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/vendor"
)

// rustMenuVendor names the one vendor of the model menu cases; the rules do
// not depend on which it is.
const rustMenuVendor = "v"

var _ = flag.Bool("update", false, "rewrite the vectors the Rust port reads")

type rustCase struct {
	Fn   string `json:"fn"`
	Args []any  `json:"args"`
	Want any    `json:"want"`
}

// rustArgs reads the arguments of one case by position.
type rustArgs struct {
	t   *testing.T
	raw []json.RawMessage
}

func (a rustArgs) read(i int, into any) {
	a.t.Helper()
	if err := json.Unmarshal(a.raw[i], into); err != nil {
		a.t.Fatalf("argument %d: %v", i, err)
	}
}

func (a rustArgs) text(i int) (v string) {
	a.read(i, &v)
	return v
}

func (a rustArgs) flag(i int) (v bool) {
	a.read(i, &v)
	return v
}

func (a rustArgs) number(i int) (v int) {
	a.read(i, &v)
	return v
}

func (a rustArgs) list(i int) (v []string) {
	a.read(i, &v)
	return v
}

func (a rustArgs) table(i int) (v [][]any) {
	a.read(i, &v)
	return v
}

// rustCell is one cell of a row of the inputs file; any other type reads as empty.
func rustCell(row []any, i int) string {
	v, ok := row[i].(string)
	if !ok {
		return ""
	}
	return v
}

func rustNumber(row []any, i int) int64 {
	v, ok := row[i].(float64)
	if !ok {
		return 0
	}
	return int64(v)
}

func rustSessions(rows [][]any) []vendor.DraftSession {
	out := make([]vendor.DraftSession, 0, len(rows))
	for _, r := range rows {
		out = append(out, vendor.DraftSession{
			Vendor: rustCell(r, 0), WorkspaceID: rustCell(r, 1), RootName: rustCell(r, 2),
			Model: rustCell(r, 3), Effort: rustCell(r, 4), UpdatedAt: rustCell(r, 5),
		})
	}
	return out
}

func rustListing(unavailable string) *vendor.Listing {
	const extra = 9
	models := make([]vendor.Model, 0, extra+2)
	models = append(models,
		vendor.Model{ID: "default", Label: "Default", IsDefault: true},
		vendor.Model{ID: "opus", Label: "Opus", Efforts: []string{"low"}, EffortsKnown: true})
	for i := range extra {
		models = append(models, vendor.Model{ID: "m" + string(rune('0'+i)), IsDefault: i == 0})
	}
	return &vendor.Listing{Models: models, UnavailableReason: unavailable}
}

func rustTextRules() map[string]func(a rustArgs) any {
	return map[string]func(a rustArgs) any{
		"sanitize_title":           func(a rustArgs) any { return vendor.SanitizeTitle(a.text(0)) },
		"sanitize_description":     func(a rustArgs) any { return vendor.SanitizeDescription(a.text(0)) },
		"sanitize_label":           func(a rustArgs) any { return vendor.SanitizeLabel(a.text(0)) },
		"sanitize_quota_text":      func(a rustArgs) any { return vendor.SanitizeQuotaText(a.text(0), a.number(1)) },
		"sanitize_attachment_name": func(a rustArgs) any { return vendor.SanitizeAttachmentName(a.text(0)) },
		"format_version":           func(a rustArgs) any { return vendor.FormatVersion(a.text(0)) },
		"normalize_media_type":     func(a rustArgs) any { return vendor.NormalizeAttachmentMediaType(a.text(0), a.text(1)) },
		"queue_preview":            func(a rustArgs) any { return vendor.QueuePreview(a.text(0), a.number(1)) },
		"is_fugue_command":         func(a rustArgs) any { return vendor.IsFugueCommand(a.text(0)) },
		"validate_account_id":      func(a rustArgs) any { return vendor.ValidateAccountID(a.text(0)) == nil },
		"format_attachment_size":   func(a rustArgs) any { return vendor.FormatAttachmentSize(int64(a.number(0))) },
		"is_stopped_state":         func(a rustArgs) any { return vendor.IsStoppedState(a.text(0)) },
		"send_resumes":             func(a rustArgs) any { return vendor.SendResumes(a.flag(0), a.text(1), a.text(2), a.text(3)) },
		"locked_text":              func(a rustArgs) any { return vendor.LockedText(a.text(0)) },
		"effort_reset_note":        func(a rustArgs) any { return vendor.EffortResetNote(a.text(0), a.text(1), a.list(2)) },
	}
}

func rustComposerRules() map[string]func(a rustArgs) any {
	return map[string]func(a rustArgs) any{
		"decide_enter":     rustDecideEnter,
		"stopped_notice":   rustStoppedNotice,
		"command_menu":     rustCommandMenu,
		"model_menu":       rustModelMenu,
		"check_candidates": rustCandidates,
		"effort_chip": func(a rustArgs) any {
			c := vendor.NewEffortChip(a.text(0), vendor.EffortSwitch(a.text(1)), a.flag(2), a.flag(3))
			return []any{c.Label, c.Pending, c.ReadOnly, c.Tooltip}
		},
		"model_chip_label": func(a rustArgs) any {
			model, effort := vendor.ModelChipLabel(a.text(0), a.text(1), a.text(2), a.flag(3))
			return []any{model, effort}
		},
		"effort_menu": func(a rustArgs) any {
			offered := vendor.EffortMenu(a.list(0), a.flag(1))
			menu := make([]any, 0, len(offered))
			for _, l := range offered {
				menu = append(menu, []any{l.ID, l.Label})
			}
			return menu
		},
		"default_draft_choice": func(a rustArgs) any {
			c := vendor.DefaultDraftChoice(a.text(0), a.list(1), rustSessions(a.table(2)))
			return []any{c.Vendor, c.Model, c.Effort, c.WorkspaceID, c.RootName}
		},
		"draft_send_guard": func(a rustArgs) any {
			blocked, hint := vendor.DraftSendGuard(a.flag(0), a.list(1), a.text(2))
			return []any{blocked, hint}
		},
		"recent_models": func(a rustArgs) any {
			return append([]string{}, vendor.RecentModels(rustSessions(a.table(0)), a.text(1), a.text(2))...)
		},
		"efforts_for_model": func(a rustArgs) any {
			return append([]string{}, vendor.EffortsForModel(a.list(0), rustListing(a.text(1)), a.text(2))...)
		},
	}
}

func rustDecideEnter(a rustArgs) any {
	bits := a.number(2)
	d := vendor.DecideEnter(&vendor.ComposerFacts{
		State: a.text(0), WaitingReason: a.text(1), Steer: bits&1 != 0, Stopped: bits&2 != 0, SendResumes: bits&4 != 0,
		LockedText: "locked", Queued: a.number(3),
	})
	return []any{d.Action, d.Reason}
}

func rustStoppedNotice(a rustArgs) any {
	s := vendor.StoppedSession{
		State: a.text(0), CloseReason: a.text(1), ResumeBlock: a.text(2), Resumable: a.flag(3),
		LastTurnUnknown: a.flag(4), DisplayName: a.text(6),
	}
	a.read(5, &s.ExitCode)
	n := vendor.NewStoppedNotice(&s)
	return []any{n.Title, n.Reason, n.Next, n.NeedsBanner}
}

func rustCommandMenu(a rustArgs) any {
	names := a.list(0)
	commands := make([]vendor.SlashCommand, 0, len(names))
	for _, n := range names {
		commands = append(commands, vendor.SlashCommand{Name: n, Description: "d " + n})
	}
	fugue := []vendor.FugueCommandEntry{{Name: "/swarm", Available: true}, {Name: "review-all"}}
	o := vendor.CommandMenuOptions{Draft: a.flag(2), MidPrompt: a.flag(3)}
	m := vendor.BuildCommandMenu(commands, fugue, a.flag(4), a.text(1), o)
	groups := make([]any, 0, len(m.Groups))
	for _, g := range m.Groups {
		rows := make([]any, 0, len(g.Rows))
		for _, r := range g.Rows {
			rows = append(rows, []any{r.Key, r.Group, r.Name, r.Description, r.Disabled, r.Reason})
		}
		groups = append(groups, []any{g.ID, g.Label, rows})
	}
	return []any{m.Note, m.Show, groups}
}

func rustMenuRows(list []vendor.MenuRow) []any {
	rows := make([]any, 0, len(list))
	for _, x := range list {
		rows = append(rows, []any{x.Default, x.ID, x.Label, x.Sub, x.Checked})
	}
	return rows
}

func rustModelMenu(a rustArgs) any {
	outcome, login := a.text(0), a.text(1)
	in := vendor.MenuVendorInput{
		Vendor: rustMenuVendor, ProbeKnown: outcome != "ok" || login != "", Outcome: outcome, Login: login,
		Listing: rustListing(a.text(2)),
	}
	choice := vendor.DraftChoice{Vendor: rustMenuVendor, Model: "opus"}
	built := vendor.BuildModelMenu([]vendor.MenuVendorInput{in}, &choice, a.text(3))
	groups := make([]any, 0, len(built))
	for _, g := range built {
		groups = append(groups, []any{g.Vendor, g.Title, g.Reason, rustMenuRows(g.Rows), rustMenuRows(g.More), g.Loading})
	}
	return groups
}

func rustCandidates(a rustArgs) any {
	rows := a.table(0)
	files := make([]vendor.AttachmentCandidate, 0, len(rows))
	for _, f := range rows {
		files = append(files, vendor.AttachmentCandidate{Name: rustCell(f, 0), MediaType: rustCell(f, 1), Size: rustNumber(f, 2)})
	}
	c := vendor.Capability{ImageInput: a.flag(1), FileInput: a.flag(2)}
	checked := vendor.CheckAttachmentCandidates(files, &c)
	verdicts := make([]any, 0, len(checked))
	for _, v := range checked {
		verdicts = append(verdicts, []any{v.Name, v.MediaType, v.Err})
	}
	return verdicts
}

// rustTransition appends the case of one accepted transition.
func rustTransition(out []rustCase, s vendor.State, f vendor.Fact) []rustCase {
	next, effects, err := vendor.Transition(s, f)
	if err != nil {
		return out
	}
	list := make([]any, 0, len(effects))
	for _, e := range effects {
		list = append(list, []any{e.Kind, e.Outcome, e.Code, e.Reason})
	}
	args := []any{s.Kind, s.Reason, f.Kind, f.Reason, f.Code}
	return append(out, rustCase{"transition", args, []any{next.Kind, next.Reason, list}})
}

// rustStateCases lists the accepted transitions only: every other combination
// of these values is refused.
func rustStateCases() []rustCase {
	states := []vendor.SessionState{
		vendor.StateStarting, vendor.StateReady, vendor.StateRunning, vendor.StateAwaitingApproval,
		vendor.StateWaiting, vendor.StateDetached, vendor.StateClosed,
	}
	reasons := []vendor.WaitingReason{"", vendor.WaitingVaultLocked, vendor.WaitingQuota, vendor.WaitingCapacity}
	facts := []vendor.FactKind{
		vendor.FactReady, vendor.FactFugueSend, vendor.FactVendorTurn, vendor.FactApprovalRequested, vendor.FactApprovalGranted,
		vendor.FactApprovalDenied, vendor.FactTurnCompleted, vendor.FactTurnInterrupted, vendor.FactTurnFailed, vendor.FactTurnUnknown,
		vendor.FactWait, vendor.FactUnlocked, vendor.FactProcessExited, vendor.FactHostRestarted, vendor.FactDetach, vendor.FactResume,
		vendor.FactClose,
	}
	inputs := make([]vendor.Fact, 0, 2*len(facts)*len(reasons))
	for _, f := range facts {
		for _, r := range reasons {
			inputs = append(inputs, vendor.Fact{Kind: f, Reason: r}, vendor.Fact{Kind: f, Reason: r, Code: "boom"})
		}
	}
	out := make([]rustCase, 0, len(states)*len(inputs))
	for _, s := range states {
		for _, r := range reasons {
			for _, f := range inputs {
				out = rustTransition(out, vendor.State{Kind: s, Reason: r}, f)
			}
		}
	}
	return out
}

func rustInputCases(t *testing.T) []rustCase {
	t.Helper()
	raw, err := os.ReadFile(filepath.Join("testdata", "rust_inputs.json"))
	if err != nil {
		t.Fatal(err)
	}
	var inputs [][]json.RawMessage
	if err := json.Unmarshal(raw, &inputs); err != nil {
		t.Fatal(err)
	}
	text, composer := rustTextRules(), rustComposerRules()
	out := make([]rustCase, 0, len(inputs))
	for _, input := range inputs {
		var name string
		if err := json.Unmarshal(input[0], &name); err != nil {
			t.Fatal(err)
		}
		rule, ok := text[name]
		if !ok {
			rule, ok = composer[name]
		}
		if !ok {
			t.Fatalf("no rule %q", name)
		}
		args := make([]any, 0, len(input)-1)
		for _, a := range input[1:] {
			args = append(args, a)
		}
		out = append(out, rustCase{name, args, rule(rustArgs{t, input[1:]})})
	}
	return out
}

func TestRustParityVectorsAreCurrent(t *testing.T) {
	t.Parallel()
	var encoded strings.Builder
	encoded.WriteString("[\n")
	for i, c := range append(rustStateCases(), rustInputCases(t)...) {
		raw, err := json.Marshal(c)
		if err != nil {
			t.Fatal(err)
		}
		if i > 0 {
			encoded.WriteString(",\n")
		}
		encoded.Write(raw)
	}
	encoded.WriteString("\n]\n")
	path := filepath.Join("testdata", "rust_vectors.json")
	if f := flag.Lookup("update"); f != nil && f.Value.String() == "true" {
		if err := os.WriteFile(path, []byte(encoded.String()), 0o600); err != nil {
			t.Fatal(err)
		}
		return
	}
	stored, err := os.ReadFile(filepath.Clean(path))
	if err != nil {
		t.Fatal(err)
	}
	var want, current any
	if err := json.Unmarshal(stored, &want); err != nil {
		t.Fatal(err)
	}
	if err := json.Unmarshal([]byte(encoded.String()), &current); err != nil {
		t.Fatal(err)
	}
	if diff := cmp.Diff(want, current); diff != "" {
		t.Errorf("the vectors are stale (-file +current):\n%s", diff)
	}
}
