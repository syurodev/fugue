package interaction

import (
	"encoding/json"
	"flag"
	"os"
	"strings"
	"testing"
)

// The decision table core/crates/interaction compares with: every combination of
// its inputs, in this order, one letter each.
var _ = flag.Bool("update-decide-parity", false, "rewrite the decision table the Rust port reads")

const decideParityFile = "../../core/crates/interaction/testdata/decide.json"

type parityTags struct{ confirm bool }

func (t parityTags) RequiresConfirmation(string) bool { return t.confirm }
func (parityTags) PolicyRevision(string) uint64       { return 0 }

func decideLetter(t *testing.T, v *Verdict) byte {
	t.Helper()
	switch {
	case v.Kind == VerdictRun && v.Outcome == OutcomeAllowedSession:
		return 'G'
	case v.Kind == VerdictRun:
		return 'R'
	case v.Kind == VerdictRefuse && v.Reason == RefusePlanMode:
		return 'P'
	case v.Kind == VerdictAsk && len(v.Offers) == 1:
		return 'O'
	case v.Kind == VerdictAsk && v.Escalation:
		return 'E'
	case v.Kind == VerdictAsk:
		return 'S'
	}
	t.Fatalf("unexpected verdict %+v", v)
	return 0
}

type decideShape struct {
	confirm Confirm
	risk    Risk
	custom  Confirm
}

func decideShapes(risks []Risk) []decideShape {
	confirms := []Confirm{ConfirmNever, ConfirmEnvTag, ConfirmAlways, ConfirmCustom}
	var shapes []decideShape
	for _, c := range confirms {
		if c != ConfirmCustom {
			shapes = append(shapes, decideShape{confirm: c})
			continue
		}
		for _, r := range risks {
			for _, effective := range confirms {
				shapes = append(shapes, decideShape{confirm: c, risk: r, custom: effective})
			}
		}
	}
	return shapes
}

// decideCase appends the verdicts of one mode, risk and shape under every
// combination of the flags of a call. Bits: target, critical, escalation, shell
// ask, grant, key.
func decideCase(t *testing.T, out *strings.Builder, mode ApprovalMode, risk Risk, s decideShape) {
	t.Helper()
	for bits := range 64 {
		for _, tags := range []TagPolicy{nil, parityTags{false}, parityTags{true}} {
			call := Call{
				HasTarget: bits&1 != 0, Critical: bits&2 != 0, NeedsEscalation: bits&4 != 0,
				ShellAsk: bits&8 != 0, EffectiveRisk: s.risk, EffectiveConfirm: s.custom,
			}
			if bits&32 != 0 {
				call.GrantScopeKey = "k"
			}
			granted := bits&16 != 0
			verdict, err := Decide(mode, Descriptor{Risk: risk, Confirm: s.confirm}, call, tags,
				GrantLookupFunc(func(string) bool { return granted }))
			if err != nil {
				t.Fatal(err)
			}
			out.WriteByte(decideLetter(t, &verdict))
		}
	}
}

func decideTable(t *testing.T) string {
	t.Helper()
	risks := []Risk{RiskRead, RiskWrite, RiskDestructive, RiskExternal}
	shapes := decideShapes(risks)
	var out strings.Builder
	for _, mode := range []ApprovalMode{ModePlan, ModeAsk, ModeAuto, ModeFull} {
		for _, risk := range risks {
			for _, s := range shapes {
				decideCase(t, &out, mode, risk, s)
			}
		}
	}
	return out.String()
}

func TestDecideTableForTheRustPortIsCurrent(t *testing.T) {
	t.Parallel()
	encoded, err := json.Marshal(map[string]string{"table": decideTable(t)})
	if err != nil {
		t.Fatal(err)
	}
	encoded = append(encoded, '\n')
	if set := flag.Lookup("update-decide-parity"); set != nil && set.Value.String() == "true" {
		if writeErr := os.WriteFile(decideParityFile, encoded, 0o600); writeErr != nil {
			t.Fatal(writeErr)
		}
		return
	}
	want, err := os.ReadFile(decideParityFile)
	if err != nil {
		t.Fatal(err)
	}
	if string(want) != string(encoded) {
		t.Fatal("the table the Rust port reads is stale: run this test with -update-decide-parity")
	}
}
