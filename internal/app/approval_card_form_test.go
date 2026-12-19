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

func TestCardFormCountsInResponseBudget(t *testing.T) {
	t.Parallel()
	detail := strings.Repeat("a", 200<<10)
	n := CardResponseBudgetBytes/len(detail) + 2
	views := make([]PendingInteractionView, 0, n+1)
	big := questionView(InteractionQuestion{QuestionID: "q", Prompt: strings.Repeat("p", interaction.MaxPromptBytes), AllowText: true})
	big.Body = strings.Repeat("b", interaction.MaxPromptBytes)
	views = append(views, *big)
	base := BuildApprovalCard(big)
	if cardFormSize(&base) < 2*interaction.MaxPromptBytes {
		t.Fatalf("form size %d does not count body and prompt", cardFormSize(&base))
	}
	for range n {
		views = append(views, PendingInteractionView{Kind: "confirm", Tool: tBash, Detail: `{"x":"` + detail + `"}`, OfferedOutcomes: []string{tDenied}})
	}
	cards := BuildApprovalCards(views)
	if len(cards) != len(views) {
		t.Fatalf("cards %d", len(cards))
	}
	if cards[len(cards)-1].Preview.FullInput != "" && !cards[len(cards)-1].Preview.FullInputOmitted {
		t.Fatal("last card must be over budget")
	}
}
