package app

// FUG-321: a Claude AskUserQuestion reaches the user as a question card with
// the model's own questions, and the answer travels back keyed by question
// text; ExitPlanMode keeps its generic card and answer shape.

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/testutil"
)

const (
	askOptSummary      = "Summary"
	askOptIntroduction = "Introduction"
	askOptConclusion   = "Conclusion"
)

func (f *approveFixture) sendInteraction(t *testing.T, cmdID, prefix, requestID string) {
	t.Helper()
	if err := f.svc.Send(t.Context(), testAppPrincipal, VendorInput{CommandID: cmdID, SessionID: f.session.ID, Text: prefix + requestID}); err != nil {
		t.Fatal(err)
	}
}

// answerFrame waits for the control_response the fake CLI recorded and
// returns its payload.
func (f *approveFixture) answerFrame(t *testing.T, requestID string) string {
	t.Helper()
	var line string
	testutil.Spin(t, "the fake CLI to record the answer frame", func() bool {
		raw, err := os.ReadFile(filepath.Clean(filepath.Join(f.rootDir, fakeClaudeStdinFile)))
		if err != nil {
			return false
		}
		for _, l := range strings.Split(string(raw), "\n") {
			if strings.Contains(l, `"request_id":"`+requestID+`"`) {
				line = l
				return true
			}
		}
		return false
	})
	return line
}

func TestClaudeAskUserQuestionRelayAnswersKeyedByQuestionText(t *testing.T) {
	t.Parallel()
	f := newApproveFixture(t)
	sub := f.subscribeInteractions(t)

	f.sendInteraction(t, "cc-ask-1", fakeCLIAskQuestion, "req-ask-1")
	prompt := awaitRequested(t, sub)
	if prompt.Summary != "How should I format the output?; Which sections should I include?" {
		t.Fatalf("summary = %q, want the question texts", prompt.Summary)
	}
	want := []InteractionQuestion{
		{
			QuestionID: "q1", Prompt: "How should I format the output?", Header: "Format", AllowText: true,
			Options: []InteractionOption{{ID: askOptSummary, Label: askOptSummary, Description: "Brief overview"}, {ID: "Detailed", Label: "Detailed", Description: "Full explanation"}},
		},
		{
			QuestionID: "q2", Prompt: "Which sections should I include?", Header: "Sections", AllowText: true, MultiSelect: true,
			Options: []InteractionOption{{ID: askOptIntroduction, Label: askOptIntroduction, Description: "Opening context"}, {ID: askOptConclusion, Label: askOptConclusion, Description: "Final summary"}},
		},
	}
	if diff := cmp.Diff(want, prompt.Questions); diff != "" {
		t.Fatalf("relayed questions (-want +got):\n%s", diff)
	}
	if _, err := f.inter.Answer(t.Context(), &AnswerInteractionCommand{
		CommandID: "cmd-ask-1", Principal: testAppPrincipal, Incarnation: f.inter.Incarnation(),
		RequestID: prompt.RequestID, Outcome: OutcomeAnswered,
		Answers: []InteractionAnswer{
			{QuestionID: "q1", OptionIDs: []string{askOptSummary}},
			{QuestionID: "q2", OptionIDs: []string{askOptIntroduction}, Text: "an appendix"},
		},
	}); err != nil {
		t.Fatal(err)
	}
	frame := f.answerFrame(t, "req-ask-1")
	wantAnswers := `"answers":{"How should I format the output?":"Summary","Which sections should I include?":"Introduction, an appendix"}`
	if !strings.Contains(frame, `"behavior":"allow","updatedInput":{"questions":[{"question":"How should I format the output?"`) || !strings.Contains(frame, wantAnswers) {
		t.Fatalf("answer frame = %s, want updatedInput with the questions and %s", frame, wantAnswers)
	}
}

func TestClaudeExitPlanModeRelayIsUnchanged(t *testing.T) {
	t.Parallel()
	f := newApproveFixture(t)
	sub := f.subscribeInteractions(t)

	f.sendInteraction(t, "cc-plan-1", fakeCLIExitPlan, "req-plan-1")
	prompt := awaitRequested(t, sub)
	if prompt.Kind != "question" || prompt.Summary != "ExitPlanMode" || prompt.Detail != "" {
		t.Fatalf("ExitPlanMode prompt = kind %q summary %q detail %q, want the generic question card", prompt.Kind, prompt.Summary, prompt.Detail)
	}
	want := []InteractionQuestion{{QuestionID: "toolu-ask", Prompt: "ExitPlanMode", AllowText: true}}
	if diff := cmp.Diff(want, prompt.Questions); diff != "" {
		t.Fatalf("ExitPlanMode questions (-want +got):\n%s", diff)
	}
	if _, err := f.inter.Answer(t.Context(), &AnswerInteractionCommand{
		CommandID: "cmd-plan-1", Principal: testAppPrincipal, Incarnation: f.inter.Incarnation(),
		RequestID: prompt.RequestID, Outcome: OutcomeAnswered,
		Answers: []InteractionAnswer{{QuestionID: "toolu-ask", Text: "go ahead"}},
	}); err != nil {
		t.Fatal(err)
	}
	frame := f.answerFrame(t, "req-plan-1")
	if !strings.Contains(frame, `"response":{"behavior":"allow","answers":{"toolu-ask":["go ahead"]}}`) {
		t.Fatalf("ExitPlanMode answer frame = %s, want the unchanged allow shape", frame)
	}
}
