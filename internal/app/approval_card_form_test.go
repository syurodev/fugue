package app

import (
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/interaction"
)

const (
	fKindQuestion = "question"
	fRLM          = "\u05d0" // Hebrew letter: strong right-to-left
	fZWSP         = "\u200b"
	fGlobal       = "Global"
)

func questionView(qs ...InteractionQuestion) *PendingInteractionView {
	return &PendingInteractionView{
		Kind: fKindQuestion, Tool: "ask", Summary: "q", Questions: qs,
		OfferedOutcomes: []string{tAnswered, tCancelled},
	}
}

func TestCardFormKinds(t *testing.T) {
	t.Parallel()
	conf := BuildApprovalCard(&PendingInteractionView{Kind: "confirm", Tool: tBash, Summary: "x", OfferedOutcomes: []string{tDenied}})
	if conf.Kind != CardKindConfirm || conf.Heading != "Approval required" || conf.DenyNoteMaxBytes != interaction.MaxNoteBytes {
		t.Fatalf("confirm: %+v", conf)
	}
	q := BuildApprovalCard(questionView())
	if q.Kind != CardKindQuestion || q.Heading != "Agent question" || q.SubmitLabel != "Submit answer" || q.DenyNoteMaxBytes != 0 {
		t.Fatalf("question: %+v", q)
	}
	sel := BuildApprovalCard(&PendingInteractionView{Kind: CardKindSelect, Summary: "pick", OfferedOutcomes: []string{tAllowedOnce, tDenied}})
	if sel.Kind != CardKindSelect || sel.Heading != "Selection required" || sel.Cancel != nil {
		t.Fatalf("select: %+v", sel)
	}
}

func TestCardFormTeamProposalKind(t *testing.T) {
	t.Parallel()
	team := questionView(InteractionQuestion{QuestionID: "a", Prompt: "ok?", AllowText: true})
	team.Tool = teamProposeToolName
	tc := BuildApprovalCard(team)
	if tc.Kind != CardKindTeamProposal || len(tc.Questions) != 0 || tc.Cancel != nil || tc.SubmitLabel != "" {
		t.Fatalf("team: %+v", tc)
	}
}

func TestCardFormEscapesEverything(t *testing.T) {
	t.Parallel()
	bad := "a" + fZWSP + "b"
	v := questionView(InteractionQuestion{
		QuestionID: "q1", Header: "h" + fRLM, Prompt: "p" + fZWSP, AllowText: true,
		Options: []InteractionOption{{ID: "raw\u200bid", Label: "l" + fRLM, Description: bad}},
	})
	v.Body = "body" + fZWSP
	c := BuildApprovalCard(v)
	f := c.Questions[0]
	if f.Header != `h\u{5D0}` || f.Prompt != `p\u{200B}` || f.Options[0].Label != `l\u{5D0}` || f.Options[0].Description != `a\u{200B}b` || c.Body != `body\u{200B}` {
		t.Fatalf("not escaped: %+v body=%q", f, c.Body)
	}
	if f.Options[0].ID != "raw\u200bid" {
		t.Fatalf("option id must stay raw: %q", f.Options[0].ID)
	}
	if !c.HasHiddenCharacters || !c.HasRTLCharacters {
		t.Fatalf("flags: hidden=%v rtl=%v", c.HasHiddenCharacters, c.HasRTLCharacters)
	}
	rtlOnly := BuildApprovalCard(questionView(InteractionQuestion{QuestionID: "q", Header: fRLM}))
	if rtlOnly.HasHiddenCharacters || !rtlOnly.HasRTLCharacters {
		t.Fatalf("rtl only flags: %+v", rtlOnly)
	}
}

func TestCardFormTruncation(t *testing.T) {
	t.Parallel()
	long := strings.Repeat("x", interaction.MaxPromptBytes+10)
	v := questionView(InteractionQuestion{
		QuestionID: "q", Header: long, Prompt: long, AllowText: true,
		Options: []InteractionOption{{ID: "o", Label: strings.Repeat("l", 1000), Description: strings.Repeat("d", 5000)}},
	})
	v.Body = long
	c := BuildApprovalCard(v)
	f := c.Questions[0]
	o := f.Options[0]
	if len(c.Body) != interaction.MaxPromptBytes || !c.BodyTruncated || !f.HeaderTruncated || !f.PromptTruncated || !o.LabelTruncated || !o.DescriptionTruncated {
		t.Fatalf("truncation: body=%d %+v", len(c.Body), f)
	}
}

func TestCardFormLimitsAreEnforcedConstants(t *testing.T) {
	t.Parallel()
	c := BuildApprovalCard(questionView(
		InteractionQuestion{QuestionID: "t", AllowText: true},
		InteractionQuestion{QuestionID: "s", Secret: true, AllowText: true},
	))
	text, sec := c.Questions[0], c.Questions[1]
	if text.MaxTextBytes != interaction.MaxAnswerBytes || text.TooLongMessage != "Answer exceeds the 16 KiB limit." {
		t.Fatalf("text: %+v", text)
	}
	if sec.MaxTextBytes != interaction.MaxSecretAnswerBytes || sec.TooLongMessage != "Secret exceeds the 64 KiB limit." {
		t.Fatalf("secret: %+v", sec)
	}
	if sec.AcceptsText || !sec.Secret || sec.Requirement != CardReqSecret {
		t.Fatalf("secret rules: %+v", sec)
	}
}

func TestCardFormRequirement(t *testing.T) {
	t.Parallel()
	opts := []InteractionOption{{ID: "a", Label: "A"}}
	cases := []struct {
		name string
		q    InteractionQuestion
		want string
		hint bool
	}{
		{"text only", InteractionQuestion{AllowText: true}, CardReqText, true},
		{"single", InteractionQuestion{AllowText: true, Options: opts}, CardReqOptionOrText, true},
		{"multi", InteractionQuestion{AllowText: true, MultiSelect: true, Options: opts}, CardReqOptionsOrText, true},
		{"single no text", InteractionQuestion{Options: opts}, CardReqOption, false},
		{"multi no text", InteractionQuestion{MultiSelect: true, Options: opts}, CardReqOptions, false},
	}
	for _, tc := range cases {
		f := BuildApprovalCard(questionView(tc.q)).Questions[0]
		if f.Requirement != tc.want || (f.TextPlaceholder != "") != tc.hint {
			t.Errorf("%s: requirement=%q placeholder=%q", tc.name, f.Requirement, f.TextPlaceholder)
		}
	}
}

func TestCardFormSecretWording(t *testing.T) {
	t.Parallel()
	v := questionView(InteractionQuestion{QuestionID: "s", Secret: true})
	v.WorkspaceID = testWorkspaceID
	sf := BuildApprovalCard(v).Questions[0].SecretForm
	if sf == nil || sf.WorkspaceID != testWorkspaceID || sf.SaveLabel != "Save to Secret Store" || sf.NameLabel != "Secret name" ||
		sf.ScopeGlobalLabel != fGlobal || sf.ScopeWorkspaceLabel != "Workspace" {
		t.Fatalf("secret form: %+v", sf)
	}
	if BuildApprovalCard(questionView(InteractionQuestion{QuestionID: "t", AllowText: true})).Questions[0].SecretForm != nil {
		t.Fatal("a plain question has no secret form")
	}
}

func TestCardFormCancelOutcome(t *testing.T) {
	t.Parallel()
	cases := []struct {
		offered        []string
		label, outcome string
	}{
		{[]string{tAnswered, tCancelled}, cardLabelCancel, tCancelled},
		{[]string{tAnswered, tDenied}, tDenyLabel, tDenied},
		{[]string{tAnswered, tCancelled, tDenied}, cardLabelCancel, tCancelled},
		{nil, cardLabelCancel, tCancelled},
	}
	for _, tc := range cases {
		v := questionView()
		v.OfferedOutcomes = tc.offered
		got := BuildApprovalCard(v).Cancel
		if got == nil || got.Label != tc.label || got.Outcome != tc.outcome || got.OptionID != "" {
			t.Errorf("offered %v: %+v", tc.offered, got)
		}
	}
}

func TestCardFormSelectActions(t *testing.T) {
	t.Parallel()
	v := &PendingInteractionView{
		Kind: CardKindSelect, Summary: "pick", OfferedOutcomes: []string{tAllowedOnce, tDenied},
		Options: []InteractionOption{{ID: "o1", Label: "One"}, {ID: "o2", Label: "Two" + fZWSP, Description: "d"}},
	}
	c := BuildApprovalCard(v)
	if len(c.Actions) != 3 {
		t.Fatalf("actions: %+v", c.Actions)
	}
	a := c.Actions[1]
	if a.ID != "select_2" || a.Outcome != tAllowedOnce || a.OptionID != "o2" || a.Label != `Two\u{200B}` || a.Explanation != "d" {
		t.Fatalf("option action: %+v", a)
	}
	if d := c.Actions[2]; d.ID != CardActionDeny || d.Outcome != tDenied || d.OptionID != "" || d.Label != tDenyLabel {
		t.Fatalf("deny action: %+v", d)
	}
	if !c.HasHiddenCharacters {
		t.Fatal("escaped option label must set the card flag")
	}
}

// keptFullInputs builds the cards of the views and counts the confirm cards
// that kept their full input; the first omission shows where the budget ran out.
func keptFullInputs(t *testing.T, views []PendingInteractionView) (kept int) {
	t.Helper()
	cards := BuildApprovalCards(views)
	for i := range cards {
		c := &cards[i]
		if views[i].Kind != CardKindConfirm {
			continue
		}
		switch {
		case c.Preview.FullInputOmitted:
		case c.Preview.FullInput != "":
			kept++
		default:
			t.Fatalf("card %d: full input neither kept nor omitted", i)
		}
	}
	return kept
}

func TestCardFormCountsInResponseBudget(t *testing.T) {
	t.Parallel()
	// A zero-width space in each detail makes FullInput non-empty (escaped), so
	// the budget has something to drop.
	detail := `{"x":"` + strings.Repeat("a", 200<<10) + fZWSP + `"}`
	confirms := func() []PendingInteractionView {
		out := make([]PendingInteractionView, 0, 100)
		for range 100 {
			out = append(out, PendingInteractionView{Kind: CardKindConfirm, Tool: tBash, Detail: detail, OfferedOutcomes: []string{tDenied}})
		}
		return out
	}
	big := questionView(InteractionQuestion{QuestionID: "q", Prompt: strings.Repeat("p", interaction.MaxPromptBytes), AllowText: true})
	big.Body = strings.Repeat("b", interaction.MaxPromptBytes)
	bigCard := BuildApprovalCard(big)
	if cardFormSize(&bigCard) < 2*interaction.MaxPromptBytes {
		t.Fatalf("form size %d does not count body and prompt", cardFormSize(&bigCard))
	}
	without := keptFullInputs(t, confirms())
	if without == 0 || without == 100 {
		t.Fatalf("budget must cut the confirm cards part way, kept %d", without)
	}
	// Question cards ahead of the confirm cards use budget with their form bytes.
	views := make([]PendingInteractionView, 0, 300)
	for range 200 {
		views = append(views, *big)
	}
	with := keptFullInputs(t, append(views, confirms()...))
	if with >= without {
		t.Fatalf("form bytes must count: kept %d with question cards, %d without", with, without)
	}
}

func TestCardFormUnanswerableAndOptionRules(t *testing.T) {
	t.Parallel()
	none := BuildApprovalCard(questionView(InteractionQuestion{QuestionID: "q"})).Questions[0]
	if none.Requirement != CardReqUnanswerable || none.AcceptsText || none.TextPlaceholder != "" {
		t.Fatalf("no options, no text: %+v", none)
	}
	opts := []InteractionOption{{ID: "a", Label: "A"}}
	single := BuildApprovalCard(questionView(InteractionQuestion{QuestionID: "q", Options: opts})).Questions[0]
	multi := BuildApprovalCard(questionView(InteractionQuestion{QuestionID: "q", Options: opts, MultiSelect: true})).Questions[0]
	if single.Requirement != CardReqOption || multi.Requirement != CardReqOptions {
		t.Fatalf("option rules: %q %q", single.Requirement, multi.Requirement)
	}
}

func TestCardFormPromptIsEscapedWithRTL(t *testing.T) {
	t.Parallel()
	v := questionView()
	v.Summary = "hi" + fRLM
	c := BuildApprovalCard(v)
	if c.Prompt != `Asked you: hi\u{5D0}` || !c.HasRTLCharacters || c.HasHiddenCharacters {
		t.Fatalf("prompt: %q rtl=%v hidden=%v", c.Prompt, c.HasRTLCharacters, c.HasHiddenCharacters)
	}
}

func TestCardFormSelectLabelCapMatchesOptionLabelCap(t *testing.T) {
	t.Parallel()
	long := strings.Repeat("l", 1000)
	sel := BuildApprovalCard(&PendingInteractionView{Kind: CardKindSelect, Options: []InteractionOption{{ID: "o", Label: long}}})
	q := BuildApprovalCard(questionView(InteractionQuestion{QuestionID: "q", Options: []InteractionOption{{ID: "o", Label: long}}}))
	if len(sel.Actions[0].Label) != cardOptionLabelMax || len(q.Questions[0].Options[0].Label) != cardOptionLabelMax {
		t.Fatalf("caps: %d %d", len(sel.Actions[0].Label), len(q.Questions[0].Options[0].Label))
	}
}
