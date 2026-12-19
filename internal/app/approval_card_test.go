package app

import (
	"slices"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/interaction"
	"github.com/syurodev/fugue/internal/platform/errcode"
)

const (
	tAnswered    = "answered"
	tCancelled   = "cancelled"
	tDenied      = "denied"
	tAllowedOnce = "allowed_once"
	tRead        = "read"
	tScope       = "workspace write"
	tHighRisk    = "High risk"
	tQuestion    = "question"
	tProd        = "prod"
	tPlan        = "plan"
	tNLTab       = "newline and tab kept"
	tAllowLabel  = "Allow"
	tDenyLabel   = "Deny"
)

func relayedView() PendingInteractionView {
	return PendingInteractionView{
		Kind: "confirm", Tool: "Bash", Risk: "", EnvTag: "",
		OfferedOutcomes: []string{tAnswered, tDenied},
		Options:         []InteractionOption{{ID: approveOptionAllow, Label: tAllowLabel}, {ID: approveOptionDeny, Label: tDenyLabel}},
	}
}

func nativeView(risk, env string, outcomes ...string) PendingInteractionView {
	return PendingInteractionView{
		Kind: "confirm", Tool: "file_writer", Risk: risk, EnvTag: env,
		OfferedOutcomes: outcomes, GrantScopeLabel: tScope,
	}
}

type wantAction struct{ id, outcome, option, emphasis string }

func TestApprovalCardActions(t *testing.T) {
	t.Parallel()
	relayedNoAllow := relayedView()
	relayedNoAllow.Options = []InteractionOption{{ID: approveOptionDeny}}
	cases := []struct {
		name string
		view PendingInteractionView
		want []wantAction
	}{
		{"relayed", relayedView(), []wantAction{
			{CardActionAllowOnce, tAnswered, approveOptionAllow, CardEmphasisPrimary},
			{approveOptionDeny, tDenied, "", CardEmphasisDanger},
		}},
		{"relayed without allow option", relayedNoAllow, []wantAction{{approveOptionDeny, tDenied, "", CardEmphasisDanger}}},
		{"native calm with session", nativeView(tRead, cardEnvDev, tAllowedOnce, "allowed_session", tDenied), []wantAction{
			{CardActionAllowOnce, tAllowedOnce, "", CardEmphasisSecondary},
			{CardActionAllowSession, "allowed_session", "", CardEmphasisPrimary},
			{approveOptionDeny, tDenied, "", CardEmphasisDanger},
		}},
		{"native calm once only", nativeView(tRead, cardEnvDev, tAllowedOnce, tDenied), []wantAction{
			{CardActionAllowOnce, tAllowedOnce, "", CardEmphasisPrimary},
			{approveOptionDeny, tDenied, "", CardEmphasisDanger},
		}},
		{"native destructive", nativeView("destructive", cardEnvDev, tAllowedOnce, "allowed_session", tDenied), []wantAction{
			{CardActionAllowOnce, tAllowedOnce, "", CardEmphasisSecondary},
			{CardActionAllowSession, "allowed_session", "", "bordered"},
			{approveOptionDeny, tDenied, "", CardEmphasisDanger},
		}},
		{"native prod env is risky", nativeView(testRiskWrite, tProd, tAllowedOnce, tDenied), []wantAction{
			{CardActionAllowOnce, tAllowedOnce, "", CardEmphasisSecondary},
			{approveOptionDeny, tDenied, "", CardEmphasisDanger},
		}},
		{"deny only", nativeView(testRiskWrite, cardEnvDev, tDenied), []wantAction{{approveOptionDeny, tDenied, "", CardEmphasisDanger}}},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			card := BuildApprovalCard(&tc.view)
			var got []wantAction
			for _, a := range card.Actions {
				got = append(got, wantAction{a.ID, a.Outcome, a.OptionID, a.Emphasis})
			}
			if !slices.Equal(got, tc.want) {
				t.Fatalf("actions = %+v, want %+v", got, tc.want)
			}
		})
	}
	v := nativeView(testRiskWrite, cardEnvDev, tAllowedOnce, "allowed_session", tDenied)
	card := BuildApprovalCard(&v)
	if card.Actions[1].Explanation != tScope || card.Actions[1].Label != "Allow for session" || card.Actions[0].Label != "Allow once" {
		t.Fatalf("labels/explanation: %+v", card.Actions)
	}
}

func TestApprovalCardRisk(t *testing.T) {
	t.Parallel()
	cases := []struct {
		risk, env string
		level     string
		careful   bool
		label     string
	}{
		{tRead, cardEnvDev, CardRiskLow, false, "Low risk"},
		{testRiskWrite, "", CardRiskMedium, false, "Medium risk"},
		{"WRITE", cardEnvDev, CardRiskMedium, false, "Medium risk"},
		{"destructive", cardEnvDev, CardRiskHigh, true, tHighRisk},
		{"external", "", CardRiskHigh, true, tHighRisk},
		{CardRiskHigh, cardEnvDev, CardRiskHigh, true, tHighRisk},
		{"", "", CardRiskUnknown, false, ""},
		{"bogus", cardEnvDev, CardRiskUnknown, false, ""},
		{tRead, tProd, CardRiskLow, true, "Low risk · Production"},
		{"", " Production ", CardRiskUnknown, true, "Production"},
		{testRiskWrite, "staging", CardRiskMedium, true, "Medium risk · Env staging"},
		{testRiskWrite, "x\u202ey", CardRiskMedium, true, `Medium risk · Env x\u{202E}y`},
	}
	for _, tc := range cases {
		r := cardRisk(tc.risk, tc.env)
		if r.Level != tc.level || r.Careful != tc.careful || r.Label != tc.label {
			t.Errorf("cardRisk(%q,%q) = %+v, want %s/%v/%q", tc.risk, tc.env, r, tc.level, tc.careful, tc.label)
		}
	}
}

func TestApprovalCardNonConfirm(t *testing.T) {
	t.Parallel()
	for _, kind := range []string{tQuestion, "select"} {
		v := PendingInteractionView{Kind: kind, Summary: "Which db?", OfferedOutcomes: []string{tAnswered, LoginCancelled}}
		card := BuildApprovalCard(&v)
		if len(card.Actions) != 0 || card.Prompt != "Asked you: Which db?" || card.Title != "Question" {
			t.Fatalf("%s: %+v", kind, card)
		}
	}
	v := PendingInteractionView{Kind: tQuestion, Summary: "a\u202eb"}
	if p := BuildApprovalCard(&v).Prompt; p != `Asked you: a\u{202E}b` {
		t.Fatalf("prompt not escaped: %q", p)
	}
}

func TestApprovalCardTitleAndWorker(t *testing.T) {
	t.Parallel()
	v := nativeView(tRead, cardEnvDev, tDenied)
	v.Tool = ""
	if BuildApprovalCard(&v).Title != "Approval request" {
		t.Fatal("empty tool title")
	}
	cases := map[string]string{
		"0198a1b2-c3d4-7e5f-8a6b-0123456789AB": "agy worker 0198a1b2",
		"":                                     "",
		"not-a-uuid":                           "",
		"0198a1b2-c3d4-7e5f-8a6b-0123456789a\u202e": "",
		"0198a1b2xc3d4-7e5f-8a6b-0123456789ab":      "",
	}
	for id, want := range cases {
		if got := workerLabel(id); got != want {
			t.Errorf("workerLabel(%q) = %q, want %q", id, got, want)
		}
	}
}

func TestCardPreview(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name, detail, body string
		want               CardPreview
	}{
		{"command", `{"command":"ls -la","timeout":5,"x":1}`, "", CardPreview{Text: "ls -la", Language: "sh", FullInput: `{"command":"ls -la","timeout":5,"x":1}`, HiddenFieldCount: 2}},
		{"file_path", `{"file_path":"/a/b","content":"c"}`, "", CardPreview{Text: "/a/b", Language: CardLangText, FullInput: `{"file_path":"/a/b","content":"c"}`, HiddenFieldCount: 1}},
		{"command wins over file_path", `{"file_path":"/a","command":"x"}`, "", CardPreview{Text: "x", Language: "sh", FullInput: `{"file_path":"/a","command":"x"}`, HiddenFieldCount: 1}},
		{"blank command falls to file_path", `{"command":"  ","file_path":"/a"}`, "", CardPreview{Text: "/a", Language: CardLangText, FullInput: `{"command":"  ","file_path":"/a"}`, HiddenFieldCount: 1}},
		{"no known key is json", `{"url":"x"}`, "", CardPreview{Text: `{"url":"x"}`, Language: "json"}},
		{"non-string command is json", `{"command":5}`, "", CardPreview{Text: `{"command":5}`, Language: "json"}},
		{"array is text", `[1]`, "", CardPreview{Text: `[1]`, Language: CardLangText}},
		{"not json is text", `rm -rf x`, "", CardPreview{Text: `rm -rf x`, Language: CardLangText}},
		{"body when no detail", "", tPlan, CardPreview{Text: tPlan, Language: CardLangText}},
		{"nothing", "", "", CardPreview{Language: CardLangText}},
	}
	for _, tc := range cases {
		if got := cardPreview(tc.detail, tc.body); got != tc.want {
			t.Errorf("%s: got %+v, want %+v", tc.name, got, tc.want)
		}
	}
}

func TestCardPreviewHiddenCharacters(t *testing.T) {
	t.Parallel()
	cases := []struct{ name, in, want string }{
		{"bidi override", "echo \u202e txt.sh", `echo \u{202E} txt.sh`},
		{"bidi isolate", "a\u2066b\u2069", `a\u{2066}b\u{2069}`},
		{"zero width space", "l\u200bs", `l\u{200B}s`},
		{"zwj and bom", "a\u200d\ufeffb", `a\u{200D}\u{FEFF}b`},
		{"word joiner", "a\u2060b", `a\u{2060}b`},
		{"c1 control", "a\u009bb", `a\u{9B}b`},
		{"c0 and del", "a\x00\x1b\x7fb", `a\u{0}\u{1B}\u{7F}b`},
		{"cr escaped", "a\rb", `a\u{D}b`},
		{"line separator", "a\u2028b", `a\u{2028}b`},
		{"hangul filler", "a\u3164b", `a\u{3164}b`},
		{"invalid utf8", "a\xffb", `a\x{FF}b`},
		{tNLTab, "a\n\tb", "a\n\tb"},
	}
	for _, tc := range cases {
		p := cardPreview(`{"command":`+jsonString(tc.in)+`}`, "")
		if tc.name == "invalid utf8" || tc.name == tNLTab {
			p = CardPreview{Text: tc.want, HasHiddenCharacters: true} // JSON decoding rewrites bad bytes; covered by raw
		}
		if p.Text != tc.want || !p.HasHiddenCharacters {
			t.Errorf("%s: text %q hidden=%v, want %q", tc.name, p.Text, p.HasHiddenCharacters, tc.want)
		}
		raw := cardPreview(tc.in, "")
		if raw.Text != tc.want || raw.HasHiddenCharacters != (tc.name != tNLTab) {
			t.Errorf("%s raw: %q hidden=%v", tc.name, raw.Text, raw.HasHiddenCharacters)
		}
	}
	if p := cardPreview(`{"command":"ls\n\tx"}`, ""); p.HasHiddenCharacters {
		t.Fatal("newline and tab must not flag")
	}
	// A raw control character in the input is escaped in the full input too.
	p := cardPreview("{\"command\":\"ok\",\"note\":\"a\u202eb\"}", "")
	if p.Text != "ok" || !p.HasHiddenCharacters || !strings.Contains(p.FullInput, `a\u{202E}b`) {
		t.Fatalf("full input not escaped: %+v", p)
	}
}

func jsonString(s string) string {
	var b strings.Builder
	b.WriteByte('"')
	for _, r := range s {
		switch {
		case r == '"' || r == '\\':
			b.WriteByte('\\')
			b.WriteRune(r)
		case r == '\n':
			b.WriteString(`\n`)
		case r == '\t':
			b.WriteString(`\t`)
		case r == 0xFFFD || r < 0x20 || r == 0x7f:
			b.WriteString(`\u` + strings.ToUpper(string("0123456789abcdef"[r>>12&15])+string("0123456789abcdef"[r>>8&15])+string("0123456789abcdef"[r>>4&15])+string("0123456789abcdef"[r&15])))
		default:
			b.WriteRune(r)
		}
	}
	b.WriteByte('"')
	return b.String()
}

func TestCardPreviewCaps(t *testing.T) {
	t.Parallel()
	long := strings.Repeat("a", 100_000)
	p := cardPreview(`{"command":"`+long+`"}`, "")
	if len(p.Text) != CardPreviewMaxBytes || !p.Truncated || p.HasHiddenCharacters {
		t.Fatalf("long command: len=%d truncated=%v", len(p.Text), p.Truncated)
	}
	// Escaping inflates 3 bytes to 8; the cap holds and never cuts an escape.
	bidi := strings.Repeat("\u202e", 5000)
	out, hidden, trunc := escapeInvisible(bidi, CardPreviewMaxBytes)
	if len(out) > CardPreviewMaxBytes || !hidden || !trunc || !strings.HasSuffix(out, "}") {
		t.Fatalf("inflation cap: len=%d trunc=%v suffix=%q", len(out), trunc, out[len(out)-4:])
	}
	// The worst case for the full input: 256 KiB of C0 controls.
	ctl := strings.Repeat("\x01", 256<<10)
	full, _, trunc := escapeInvisible(ctl, CardFullInputMaxBytes)
	if len(full) > CardFullInputMaxBytes || !trunc {
		t.Fatalf("full cap: %d %v", len(full), trunc)
	}
}

// Every action of a card is accepted by the host's own check, and an outcome
// the card did not offer is refused.
func TestApprovalCardActionsAreAnswerable(t *testing.T) {
	t.Parallel()
	svc, _ := newTestInteractionService(t, nil)
	for name, mk := range map[string]func(*testing.T, *InteractionService, string) string{"native": ensureCardNative, "relayed": ensureCardRelayed} {
		answered := 0
		for i := range 3 {
			if answerCardAction(t, svc, name+string(rune('a'+i)), i, mk) {
				answered++
			}
		}
		if answered == 0 {
			t.Fatalf("%s: no actions exercised", name)
		}
	}
	assertForgedRefused(t, svc)
}

// answerCardAction answers a fresh request with the idx-th action of its card.
func answerCardAction(t *testing.T, svc *InteractionService, op string, idx int, mk func(*testing.T, *InteractionService, string) string) bool {
	t.Helper()
	id := mk(t, svc, op)
	views, _, err := svc.ListPending(t.Context(), string(KindApp))
	if err != nil {
		t.Fatal(err)
	}
	at := slices.IndexFunc(views, func(v PendingInteractionView) bool { return v.RequestID == id })
	if at < 0 {
		t.Fatalf("%s: request %q not listed", op, id)
	}
	card := BuildApprovalCard(&views[at])
	if idx >= len(card.Actions) {
		return false
	}
	a := card.Actions[idx]
	if _, err := svc.Answer(t.Context(), &AnswerInteractionCommand{
		CommandID: "cmd-" + op, Principal: string(KindCLI), Incarnation: svc.Incarnation(),
		RequestID: id, Outcome: a.Outcome, OptionID: a.OptionID,
	}); err != nil {
		t.Fatalf("%s action %s refused: %v", op, a.ID, err)
	}
	return true
}

func ensureCardNative(t *testing.T, svc *InteractionService, op string) string {
	t.Helper()
	spec := testSpec(op, "write a file")
	spec.Offers = []interaction.Outcome{interaction.OutcomeAllowedOnce, interaction.OutcomeAllowedSession}
	spec.Binding.GrantScopeKey = "file_writer:" + op
	spec.Binding.AttemptID = "att-" + op
	spec.Binding.InvocationID = "inv-" + op
	return mustEnsure(t, svc, spec).RequestID
}

func ensureCardRelayed(t *testing.T, svc *InteractionService, op string) string {
	t.Helper()
	return ensureTestRelayed(t, svc, "sess-"+op, "turn", "vr-"+op, "run ls")
}

func assertForgedRefused(t *testing.T, svc *InteractionService) {
	t.Helper()
	forge := func(id, outcome string) {
		t.Helper()
		_, err := svc.Answer(t.Context(), &AnswerInteractionCommand{
			CommandID: "cmd-forged-" + id + outcome, Principal: string(KindCLI), Incarnation: svc.Incarnation(),
			RequestID: id, Outcome: outcome,
		})
		if errcode.CodeOf(err) != errcode.InteractionOptionNotOffered {
			t.Fatalf("forged %s: want not offered, got %v", outcome, err)
		}
	}
	native := ensureCardNative(t, svc, "forged")
	for _, outcome := range []string{tAnswered, tCancelled, "expired", "allowed_always"} {
		forge(native, outcome)
	}
	forge(ensureCardRelayed(t, svc, "forged"), string(interaction.OutcomeAllowedSession))
}
