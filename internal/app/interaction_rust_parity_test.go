package app

import (
	"context"
	"flag"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/interaction"
	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
)

// The vectors core/crates/interaction replays: requests, the answers a client
// sends through this host's service and what comes of each.
var _ = flag.Bool("update-answer-parity", false, "rewrite the answer vectors the Rust port reads")

const answerParityFile = "../../core/crates/interaction/testdata/answers.json"

// The requests and what a client sends for each.
const answerCasesFile = "testdata/rust_answer_cases.json"

type answerVector struct {
	Outcome  string   `json:"outcome"`
	Option   string   `json:"option"`
	Text     int      `json:"text"`
	Stale    bool     `json:"stale"`
	Unknown  bool     `json:"unknown"`
	Answers  []string `json:"answers"`
	Code     string   `json:"code"`
	Message  string   `json:"message"`
	Resolved string   `json:"resolved"`
}

type requestVector struct {
	Name    string         `json:"name"`
	Answers []answerVector `json:"answers"`
}

type answerCase struct {
	requestVector
	Spec interaction.Spec `json:"spec"`
}

// parityAnswers reads "question=option,option:length" entries. The length is
// that of the text, and of the secret value for a secret question unless it
// ends in "t".
func parityAnswers(t *testing.T, spec *interaction.Spec, entries []string) []InteractionAnswer {
	t.Helper()
	out := make([]InteractionAnswer, 0, len(entries))
	for _, entry := range entries {
		head, length, _ := strings.Cut(entry, ":")
		id, options, _ := strings.Cut(head, "=")
		digits, asText := strings.CutSuffix(length, "t")
		n, err := strconv.Atoi(digits)
		if err != nil {
			t.Fatal(err)
		}
		answer := InteractionAnswer{QuestionID: id, Text: strings.Repeat("t", n)}
		secret := slices.ContainsFunc(spec.Questions, func(q interaction.Question) bool { return q.ID == id && q.Secret })
		if secret && !asText {
			answer.Text, answer.SecretValue = "", []byte(answer.Text)
		}
		if options != "" {
			answer.OptionIDs = strings.Split(options, ",")
		}
		out = append(out, answer)
	}
	return out
}

// parityAnswer sends one answer to a fresh host and records what came of it.
func parityAnswer(t *testing.T, request *interaction.Spec, step *answerVector) {
	t.Helper()
	spec := *request
	if spec.Relayed {
		key, err := interaction.VendorOperationKey(spec.Binding.SessionID, spec.Binding.TurnID, spec.Binding.VendorRequestID)
		if err != nil {
			t.Fatal(err)
		}
		spec.OperationID = key
	}
	clk := clock.NewFake(time.Unix(1_000_000, 0))
	owner, err := interaction.NewOwner(&interaction.Config{Clock: clk, IDs: ids.NewSequence("id"), Incarnation: "parity"})
	if err != nil {
		t.Fatal(err)
	}
	service, err := NewInteractionService(owner, NewEventHub("parity"), clk)
	if err != nil {
		t.Fatal(err)
	}
	ticket, err := service.Ensure(&spec)
	if err != nil {
		t.Fatal(err)
	}
	cmd := AnswerInteractionCommand{
		CommandID: "command", Principal: string(KindApp), Incarnation: "parity", RequestID: ticket.RequestID,
		Outcome: step.Outcome, OptionID: step.Option, Text: strings.Repeat("t", step.Text),
		Answers: parityAnswers(t, &spec, step.Answers),
	}
	if step.Stale {
		cmd.Incarnation = "parity-before"
	}
	if step.Unknown {
		cmd.RequestID = "parity-absent"
	}
	if _, answerErr := service.Answer(context.Background(), &cmd); answerErr != nil {
		code, message := errcode.Expose(answerErr)
		step.Code, step.Message = string(code), message
	}
	after, err := owner.LookupRequest(ticket.RequestID)
	if err != nil {
		t.Fatal(err)
	}
	step.Resolved = string(after.Outcome)
}

func TestAnswerVectorsForTheRustPortAreCurrent(t *testing.T) {
	t.Parallel()
	var cases []answerCase
	readRustCases(t, answerCasesFile, &cases)
	got := make([]requestVector, 0, len(cases))
	for i := range cases {
		for j := range cases[i].Answers {
			parityAnswer(t, &cases[i].Spec, &cases[i].Answers[j])
		}
		got = append(got, cases[i].requestVector)
	}
	checkRustVectors(t, answerParityFile, "update-answer-parity", got)
}
