package app

import (
	"fmt"
	"slices"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/interaction"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

const (
	tAnswered       = "answered"
	tCancelled      = "cancelled"
	tDenied         = "denied"
	tAllowedOnce    = "allowed_once"
	tRead           = "read"
	tScope          = "workspace write"
	tHighRisk       = "High risk"
	tQuestion       = "question"
	tProd           = "prod"
	tAllowLabel     = "Allow"
	tDenyLabel      = "Deny"
	tAcceptKind     = "accept"
	tDecline        = "decline"
	tLblOnce        = "Allow once"
	tLblSession     = "Allow for session"
	tAllowedSession = "allowed_session"
	tDestructive    = "destructive"
	tSession        = "session"
	tStaging        = "staging"
	tBash           = "Bash"
	tPlan           = "plan"
	tVendorClaude   = "claude"
	tVendorAgy      = "agy"
	tMethodCommand  = "item/commandExecution/requestApproval"
	tAcceptSession  = "acceptForSession"
	tTurn           = "turn"
	tConfirm        = "confirm"
)

func relayedView(opts ...InteractionOption) PendingInteractionView {
	if opts == nil {
		opts = []InteractionOption{{ID: approveOptionAllow, Label: tAllowLabel}, {ID: approveOptionDeny, Label: tDenyLabel}}
	}
	return PendingInteractionView{
		Kind: tConfirm, Tool: tBash, OfferedOutcomes: []string{tAnswered, tDenied}, Options: opts,
	}
}

func nativeView(risk, env string, outcomes ...string) PendingInteractionView {
	return PendingInteractionView{
		Kind: tConfirm, Tool: "file_writer", Risk: risk, EnvTag: env,
		OfferedOutcomes: outcomes, GrantScopeLabel: tScope,
	}
}

type wantAction struct{ id, label, outcome, option, emphasis string }

func gotActions(card *ApprovalCard) []wantAction {
	got := make([]wantAction, 0, len(card.Actions))
	for _, a := range card.Actions {
		got = append(got, wantAction{a.ID, a.Label, a.Outcome, a.OptionID, a.Emphasis})
	}
	return got
}

func TestApprovalCardActionsNative(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name string
		view PendingInteractionView
		want []wantAction
	}{
		{"calm with session", nativeView(tRead, cardEnvDev, tAllowedOnce, tAllowedSession, tDenied), []wantAction{
			{CardActionAllowOnce, tLblOnce, tAllowedOnce, "", CardEmphasisSecondary},
			{CardActionAllowSession, tLblSession, tAllowedSession, "", CardEmphasisPrimary},
			{CardActionDeny, tDenyLabel, tDenied, "", CardEmphasisDanger},
		}},
		{"unknown risk keeps session off primary", nativeView("", cardEnvDev, tAllowedOnce, tAllowedSession, tDenied), []wantAction{
			{CardActionAllowOnce, tLblOnce, tAllowedOnce, "", CardEmphasisPrimary},
			{CardActionAllowSession, tLblSession, tAllowedSession, "", CardEmphasisBordered},
			{CardActionDeny, tDenyLabel, tDenied, "", CardEmphasisDanger},
		}},
		{"calm once only", nativeView(tRead, cardEnvDev, tAllowedOnce, tDenied), []wantAction{
			{CardActionAllowOnce, tLblOnce, tAllowedOnce, "", CardEmphasisPrimary},
			{CardActionDeny, tDenyLabel, tDenied, "", CardEmphasisDanger},
		}},
		{tDestructive, nativeView(tDestructive, cardEnvDev, tAllowedOnce, tAllowedSession, tDenied), []wantAction{
			{CardActionAllowOnce, tLblOnce, tAllowedOnce, "", CardEmphasisSecondary},
			{CardActionAllowSession, tLblSession, tAllowedSession, "", CardEmphasisBordered},
			{CardActionDeny, tDenyLabel, tDenied, "", CardEmphasisDanger},
		}},
		{"prod env is careful", nativeView(testRiskWrite, tProd, tAllowedOnce, tDenied), []wantAction{
			{CardActionAllowOnce, tLblOnce, tAllowedOnce, "", CardEmphasisSecondary},
			{CardActionDeny, tDenyLabel, tDenied, "", CardEmphasisDanger},
		}},
		{"deny only", nativeView(testRiskWrite, cardEnvDev, tDenied), []wantAction{{CardActionDeny, tDenyLabel, tDenied, "", CardEmphasisDanger}}},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			card := BuildApprovalCard(&tc.view)
			if got := gotActions(&card); !slices.Equal(got, tc.want) {
				t.Fatalf("actions = %+v, want %+v", got, tc.want)
			}
		})
	}
	v := nativeView(testRiskWrite, cardEnvDev, tAllowedOnce, tAllowedSession, tDenied)
	if card := BuildApprovalCard(&v); card.Actions[1].Explanation != tScope {
		t.Fatalf("explanation: %+v", card.Actions[1])
	}
}

func opt(id, label, desc string) InteractionOption {
	return InteractionOption{ID: id, Label: label, Description: desc}
}

type relayedCase struct {
	name    string
	env     string
	options []InteractionOption
	want    []wantAction
}

func runRelayedCases(t *testing.T, cases []relayedCase) {
	t.Helper()
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			v := relayedView(tc.options...)
			v.EnvTag = tc.env
			card := BuildApprovalCard(&v)
			if got := gotActions(&card); !slices.Equal(got, tc.want) {
				t.Fatalf("actions = %+v\nwant      %+v", got, tc.want)
			}
		})
	}
}

func TestApprovalCardActionsRelayedClaudeAndCodex(t *testing.T) {
	t.Parallel()
	const sessionHint = "Allow for this session, per the vendor's own suggestion"
	runRelayedCases(t, []relayedCase{
		{"claude two options", "", nil, []wantAction{
			{CardActionAllowOnce, tLblOnce, tAnswered, approveOptionAllow, CardEmphasisPrimary},
			{CardActionDeny, tDenyLabel, tAnswered, CardActionDeny, CardEmphasisDanger},
		}},
		{"claude with session", "", []InteractionOption{opt(approveOptionAllow, tAllowLabel, ""), opt(CardActionAllowSession, tLblSession, sessionHint), opt(CardActionDeny, tDenyLabel, "")}, []wantAction{
			{CardActionAllowOnce, tLblOnce, tAnswered, approveOptionAllow, CardEmphasisPrimary},
			{CardActionAllowSession, tLblSession, tAnswered, CardActionAllowSession, CardEmphasisBordered},
			{CardActionDeny, tDenyLabel, tAnswered, CardActionDeny, CardEmphasisDanger},
		}},
		{"codex command", "", []InteractionOption{opt(tAcceptKind, tAcceptKind, ""), opt(tAcceptSession, tAcceptSession, ""), opt("acceptWithExecpolicyAmendment", "x", ""), opt(tDecline, tDecline, ""), opt(CardActionCancel, CardActionCancel, "")}, []wantAction{
			{CardActionAllowOnce, tLblOnce, tAnswered, tAcceptKind, CardEmphasisPrimary},
			{CardActionAllowSession, tLblSession, tAnswered, tAcceptSession, CardEmphasisBordered},
			{CardActionAllowAlways, "Always allow", tAnswered, "acceptWithExecpolicyAmendment", CardEmphasisBordered},
			{CardActionDeny, tDenyLabel, tAnswered, tDecline, CardEmphasisDanger},
			{CardActionCancel, "Cancel", tAnswered, CardActionCancel, CardEmphasisBordered},
		}},
		{"codex careful", tProd, []InteractionOption{opt(tAcceptKind, tAcceptKind, ""), opt(tAcceptSession, tAcceptSession, ""), opt(tDecline, tDecline, "")}, []wantAction{
			{CardActionAllowOnce, tLblOnce, tAnswered, tAcceptKind, CardEmphasisSecondary},
			{CardActionAllowSession, tLblSession, tAnswered, tAcceptSession, CardEmphasisBordered},
			{CardActionDeny, tDenyLabel, tAnswered, tDecline, CardEmphasisDanger},
		}},
	})
	v := relayedView(opt(approveOptionAllow, tAllowLabel, ""), opt(CardActionAllowSession, "x", sessionHint), opt(CardActionDeny, tDenyLabel, ""))
	if e := BuildApprovalCard(&v).Actions[1].Explanation; e != sessionHint {
		t.Fatalf("session explanation %q", e)
	}
}

func TestApprovalCardActionsRelayedAcpAndUnknown(t *testing.T) {
	t.Parallel()
	runRelayedCases(t, []relayedCase{
		{"codex permissions", "", []InteractionOption{opt(tTurn, tTurn, ""), opt(tSession, tSession, ""), opt(tDecline, tDecline, "")}, []wantAction{
			{CardActionAllowTurn, "Allow for this turn", tAnswered, tTurn, CardEmphasisBordered},
			{CardActionAllowSession, tLblSession, tAnswered, tSession, CardEmphasisBordered},
			{CardActionDeny, tDenyLabel, tAnswered, tDecline, CardEmphasisDanger},
		}},
		{"acp kinds beat ids", "", []InteractionOption{opt(approveOptionAllow, "Always", CardActionAllowAlways), opt("opt-b", "Once", CardActionAllowOnce), opt("opt-c", "Nope", "reject_once"), opt("opt-d", "Never", "reject_always")}, []wantAction{
			{CardActionAllowOnce, tLblOnce, tAnswered, "opt-b", CardEmphasisPrimary},
			{CardActionAllowAlways, "Always allow", tAnswered, approveOptionAllow, CardEmphasisBordered},
			{CardActionDeny, tDenyLabel, tAnswered, "opt-c", CardEmphasisDanger},
			{CardActionDenyAlways, "Always deny", tAnswered, "opt-d", CardEmphasisDanger},
		}},
		{"unknown option is neutral", "", []InteractionOption{opt("zz", "Do it\u202e", "")}, []wantAction{
			{CardActionOther, `Do it\u{202E}`, tAnswered, "zz", CardEmphasisBordered},
			{CardActionDeny, tDenyLabel, tDenied, "", CardEmphasisDanger},
		}},
		{"duplicate kinds get unique ids", "", []InteractionOption{opt("a", "A", CardActionAllowOnce), opt("b", "B", CardActionAllowOnce)}, []wantAction{
			{CardActionAllowOnce, tLblOnce, tAnswered, "a", CardEmphasisPrimary},
			{"allow_once_2", tLblOnce, tAnswered, "b", CardEmphasisPrimary},
		}},
	})
}

// Every action of every shape names an option the request has and an outcome
// it offers, and a wider grant is never primary on a careful request.
func TestApprovalCardActionsAreOffered(t *testing.T) {
	t.Parallel()
	optionSets := [][]InteractionOption{
		nil,
		{opt(approveOptionAllow, "", ""), opt(CardActionAllowSession, "", "hint"), opt(CardActionDeny, "", "")},
		{opt(tAcceptKind, "", ""), opt(tAcceptSession, "", ""), opt("acceptWithExecpolicyAmendment", "", ""), opt(tDecline, "", ""), opt(CardActionCancel, "", "")},
		{opt("x", "", CardActionAllowAlways), opt("y", "", "reject_always"), opt("z", "", "weird")},
	}
	for si, set := range optionSets {
		for _, env := range []string{"", cardEnvDev, tProd, tStaging} {
			for _, risk := range []string{"", tRead, testRiskWrite, tDestructive} {
				v := relayedView(set...)
				v.Risk, v.EnvTag = risk, env
				assertOffered(t, fmt.Sprintf("relayed %d/%s/%s", si, env, risk), &v)
			}
		}
	}
	for _, outs := range [][]string{{tAllowedOnce}, {tAllowedOnce, tAllowedSession, tDenied}, {tDenied}} {
		for _, env := range []string{"", tProd} {
			v := nativeView(testRiskWrite, env, outs...)
			assertOffered(t, fmt.Sprintf("native %v/%s", outs, env), &v)
		}
	}
}

func assertOffered(t *testing.T, name string, v *PendingInteractionView) {
	t.Helper()
	card := BuildApprovalCard(v)
	ids := map[string]bool{}
	for _, a := range card.Actions {
		if ids[a.ID] {
			t.Errorf("%s: duplicate id %q", name, a.ID)
		}
		ids[a.ID] = true
		if !slices.Contains(v.OfferedOutcomes, a.Outcome) {
			t.Errorf("%s: outcome %q of %s not offered", name, a.Outcome, a.ID)
		}
		if a.OptionID != "" && !slices.ContainsFunc(v.Options, func(o InteractionOption) bool { return o.ID == a.OptionID }) {
			t.Errorf("%s: option %q of %s not in Options", name, a.OptionID, a.ID)
		}
		wide := strings.HasPrefix(a.ID, CardActionAllowSession) || strings.HasPrefix(a.ID, CardActionAllowAlways)
		if wide && card.Risk.Careful && a.Emphasis == CardEmphasisPrimary {
			t.Errorf("%s: %s is primary on a careful request", name, a.ID)
		}
		if strings.HasPrefix(a.ID, CardActionAllowAlways) && a.Emphasis == CardEmphasisPrimary {
			t.Errorf("%s: always allow is primary", name)
		}
	}
}

func TestApprovalCardRisk(t *testing.T) {
	t.Parallel()
	cases := []struct {
		risk, env string
		level     string
		careful   bool
		label     string
		tone      string
	}{
		{tRead, cardEnvDev, CardRiskLow, false, "Low risk", CardToneInfo},
		{testRiskWrite, "", CardRiskMedium, false, "Medium risk", CardToneWarning},
		{"WRITE", cardEnvDev, CardRiskMedium, false, "Medium risk", CardToneWarning},
		{tDestructive, cardEnvDev, CardRiskHigh, true, tHighRisk, CardEmphasisDanger},
		{"external", "", CardRiskHigh, true, tHighRisk, CardEmphasisDanger},
		{CardRiskHigh, cardEnvDev, CardRiskHigh, true, tHighRisk, CardEmphasisDanger},
		{"", "", CardRiskUnknown, false, "", CardToneInfo},
		{"bogus", cardEnvDev, CardRiskUnknown, false, "", CardToneInfo},
		{tRead, tProd, CardRiskLow, true, "Low risk · Production", CardEmphasisDanger},
		{"", " Production ", CardRiskUnknown, true, "Production", CardEmphasisDanger},
		{"", tStaging, CardRiskUnknown, true, "Env staging", CardToneWarning},
		{testRiskWrite, tStaging, CardRiskMedium, true, "Medium risk · Env staging", CardToneWarning},
		{tDestructive, tStaging, CardRiskHigh, true, "High risk · Env staging", CardEmphasisDanger},
		{testRiskWrite, "x\u202ey", CardRiskMedium, true, `Medium risk · Env x\u{202E}y`, CardToneWarning},
	}
	for _, tc := range cases {
		r := cardRisk(tc.risk, tc.env)
		if r.Level != tc.level || r.Careful != tc.careful || r.Label != tc.label || r.Tone != tc.tone {
			t.Errorf("cardRisk(%q,%q) = %+v, want %s/%v/%q/%s", tc.risk, tc.env, r, tc.level, tc.careful, tc.label, tc.tone)
		}
	}
}

func TestApprovalCardNonConfirm(t *testing.T) {
	t.Parallel()
	for _, kind := range []string{tQuestion, "select"} {
		v := PendingInteractionView{Kind: kind, Summary: "Which db?", OfferedOutcomes: []string{tAnswered, tCancelled}}
		card := BuildApprovalCard(&v)
		// A select request now carries its deny action (FUG-419); a question none.
		wantActions := 0
		if kind == "select" {
			wantActions = 1
		}
		if len(card.Actions) != wantActions || card.Prompt != "Asked you: Which db?" || card.Title != "Question" || card.Summary != "" {
			t.Fatalf("%s: %+v", kind, card)
		}
	}
	v := PendingInteractionView{Kind: tQuestion, Summary: "a\u202eb"}
	if p := BuildApprovalCard(&v).Prompt; p != `Asked you: a\u{202E}b` {
		t.Fatalf("prompt not escaped: %q", p)
	}
	v.Summary = strings.Repeat("q", 5000)
	card := BuildApprovalCard(&v)
	if len(card.Prompt) > cardTextMaxBytes+len("Asked you: ") || !card.PromptTruncated {
		t.Fatalf("prompt cap: %d %v", len(card.Prompt), card.PromptTruncated)
	}
}

func TestApprovalCardTitleSummaryWorker(t *testing.T) {
	t.Parallel()
	v := nativeView(tRead, cardEnvDev, tDenied)
	v.Tool, v.Summary = "", "Command: ls (why)\u202e"
	card := BuildApprovalCard(&v)
	if card.Title != "Approval request" || card.Summary != `Command: ls (why)\u{202E}` {
		t.Fatalf("relayed codex card: %+v", card)
	}
	v.Tool, v.Summary = tBash, tBash
	if card = BuildApprovalCard(&v); card.Title != tBash || card.Summary != "" {
		t.Fatalf("summary equal to the tool name is dropped: %+v", card)
	}
	v.Summary = strings.Repeat("s", 3000)
	if card = BuildApprovalCard(&v); len(card.Summary) != cardTextMaxBytes || !card.SummaryTruncated {
		t.Fatalf("summary cap: %d %v", len(card.Summary), card.SummaryTruncated)
	}
	cases := map[string]string{
		"0198a1b2-c3d4-7e5f-8a6b-0123456789AB": "agy worker 0198a1b2",
		"":                                     "",
		"not-a-uuid":                           "",
		"0198a1b2-c3d4-7e5f-8a6b-0123456789a\u202e": "",
		"0198a1b2xc3d4-7e5f-8a6b-0123456789ab":      "",
		"0198a1b2-c3d4-7e5f-8a6b-0123456789ag":      "",
	}
	for id, want := range cases {
		if got := workerLabel(id); got != want {
			t.Errorf("workerLabel(%q) = %q, want %q", id, got, want)
		}
	}
}

func TestBuildApprovalCardsResponseBudget(t *testing.T) {
	t.Parallel()
	const n = 64
	views := make([]PendingInteractionView, n)
	for i := range views {
		// 200 KiB of detail with one invisible character: full_input is carried.
		views[i] = relayedView()
		views[i].RequestID = fmt.Sprint("r", i)
		views[i].Detail = `{"command":"ls","x":"` + strings.Repeat("a", 200<<10) + "\u202e" + `"}`
	}
	cards := BuildApprovalCards(views)
	total, omitted := 0, 0
	for i := range cards {
		p := &cards[i].Preview
		total += len(views[i].Detail) + len(p.FullInput) + len(p.Text)
		assertBudgetedPreview(t, i, p, i > 0 && cards[i-1].Preview.FullInputOmitted)
		if p.FullInputOmitted {
			omitted++
		}
	}
	if omitted == 0 || total > 28<<20 {
		t.Fatalf("omitted=%d total=%d MiB: the budget did not bite", omitted, total>>20)
	}
	if BuildApprovalCards(views[:3])[2].Preview.FullInputOmitted {
		t.Fatal("a small response is never cut")
	}
}

func assertBudgetedPreview(t *testing.T, i int, p *CardPreview, afterOmitted bool) {
	t.Helper()
	switch {
	case p.FullInputOmitted && (p.FullInput != "" || !p.HasHiddenCharacters):
		t.Fatalf("request %d: omitted full input must stay empty and flagged hidden: %+v", i, p)
	case !p.FullInputOmitted && p.FullInput == "":
		t.Fatalf("request %d: before the budget full input must be carried", i)
	case afterOmitted && !p.FullInputOmitted:
		t.Fatalf("request %d carries full input after an omitted one", i)
	}
}

// Every action of a card is accepted by the host's own check, and an outcome
// the card did not offer is refused.
func TestApprovalCardActionsAreAnswerable(t *testing.T) {
	t.Parallel()
	svc, _ := newTestInteractionService(t, nil)
	wantCount := map[string]int{"native": 3, "relayed": 2}
	for name, mk := range map[string]func(*testing.T, *InteractionService, string) string{"native": ensureCardNative, "relayed": ensureCardRelayed} {
		answered := 0
		for i := range 3 {
			if answerCardAction(t, svc, name+string(rune('a'+i)), i, mk) {
				answered++
			}
		}
		if answered != wantCount[name] {
			t.Fatalf("%s: answered %d actions, want %d", name, answered, wantCount[name])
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
	return ensureTestRelayed(t, svc, "sess-"+op, tTurn, "vr-"+op, "run ls")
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

// Claude's relayed approval titles its card with the tool's own name; other
// vendors have no such name.
func TestRelaySpecTitlesClaudeToolOnly(t *testing.T) {
	t.Parallel()
	claude := &vendor.ServerRequest{RequestID: "r1", Method: claudeCanUseToolMethod, Kind: vendor.ServerRequestConfirm, Summary: tBash, Options: []string{approveOptionAllow}}
	spec, err := buildCodexRelaySpec("s", "t", "op", claude)
	if err != nil || spec.Binding.ToolName != tBash {
		t.Fatalf("claude tool name: %v %q", err, spec.Binding.ToolName)
	}
	codex := &vendor.ServerRequest{RequestID: "r2", Method: tMethodCommand, Kind: vendor.ServerRequestConfirm, Summary: "Command: ls", Options: []string{tAcceptKind}}
	spec, err = buildCodexRelaySpec("s", "t", "op", codex)
	if err != nil || spec.Binding.ToolName != "" {
		t.Fatalf("codex has no tool name: %v %q", err, spec.Binding.ToolName)
	}
}
