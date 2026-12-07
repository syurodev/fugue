package claude

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendor"
)

const bloomPrompt = "How do bloom filters get false positives?"

// fixtureLines reads the recorded generate_session_title exchange.
func fixtureLines(t *testing.T) []string {
	t.Helper()
	raw, err := os.ReadFile(filepath.Join("testdata", "fixtures", "generate-session-title.jsonl"))
	if err != nil {
		t.Fatal(err)
	}
	return strings.Split(strings.TrimSpace(string(raw)), "\n")
}

// answerTitle runs one recorded control_response line through the normalizer
// and decodes the title the adapter would read from it; null decodes to "".
func answerTitle(t *testing.T, line string) string {
	t.Helper()
	n := NewNormalizer("s1")
	obs, err := n.Normalize([]byte(line))
	if err != nil || obs.ControlResponse == nil || obs.ControlResponse.Subtype != controlResponseSuccess {
		t.Fatalf("answer %s = %+v, %v", line, obs, err)
	}
	var decoded wireTitleAnswer
	if err := json.Unmarshal(n.takeControlData(obs.ControlResponse.RequestID).raw, &decoded); err != nil {
		t.Fatal(err)
	}
	if decoded.Title == nil {
		return ""
	}
	return *decoded.Title
}

// The recorded wire shape of generate_session_title: the request the adapter
// sends and the answers the CLI gives, a title and null.
func TestGenerateSessionTitleWireShape(t *testing.T) {
	t.Parallel()
	lines := fixtureLines(t)
	if len(lines) != 4 {
		t.Fatalf("fixture has %d lines, want 4", len(lines))
	}
	request, err := json.Marshal(wireControlEnvelope{
		Type: controlRequestFrame, RequestID: "t1",
		Request: wireGenerateTitleRequest{Subtype: controlGenerateTitle, Description: bloomPrompt, Persist: true},
	})
	if err != nil {
		t.Fatal(err)
	}
	if string(request) != lines[0] {
		t.Fatalf("request = %s, want the recorded %s", request, lines[0])
	}
	if got := answerTitle(t, lines[1]); got != "Bloom filter false positives" {
		t.Fatalf("title answer = %q", got)
	}
	if got := answerTitle(t, lines[3]); got != "" {
		t.Fatalf("null answer = %q, want none", got)
	}
}

// waitTitle reads observations until one carries a title.
func waitTitle(t *testing.T, s *Session) string {
	t.Helper()
	for range observationBufferSize {
		if obs := testutil.Await(t, s.Observations()); obs.Title != "" {
			return obs.Title
		}
	}
	t.Fatal("no observation carried a title")
	return ""
}

func TestSendAsksForTheTitleAtThePromptAndPublishesItSanitised(t *testing.T) {
	t.Parallel()
	sess, cwd := startControlSession(t, fakeControlOKConfigDir)
	if _, err := sess.Send(t.Context(), vendor.Input{Text: bloomPrompt}); err != nil {
		t.Fatal(err)
	}
	if title := waitTitle(t, sess); title != "Bloom filter false positives" {
		t.Fatalf("title = %q, want the sanitised answer", title)
	}
	requests := sentControlRequests(t, cwd, controlGenerateTitle)
	if len(requests) != 1 || !strings.Contains(requests[0], `"description":"`+bloomPrompt+`"`) || !strings.Contains(requests[0], `"persist":true`) {
		t.Fatalf("title requests = %q, want one with the prompt and persist", requests)
	}
}

func TestShortPromptSendsNoTitleRequest(t *testing.T) {
	t.Parallel()
	sess, cwd := startControlSession(t, fakeControlOKConfigDir)
	if _, err := sess.Send(t.Context(), vendor.Input{Text: "hi"}); err != nil {
		t.Fatal(err)
	}
	waitTurnEnd(t, sess)
	if requests := sentControlRequests(t, cwd, controlGenerateTitle); len(requests) != 0 {
		t.Fatalf("a prompt of \"hi\" sent %q", requests)
	}
}

func TestRefusedTitleLeavesTheSessionWorkingAndTheNextPromptAsksAgain(t *testing.T) {
	t.Parallel()
	sess, cwd := startControlSession(t, fakeControlRefuseConfigDir)
	ctx := t.Context()
	if _, err := sess.Send(ctx, vendor.Input{Text: bloomPrompt}); err != nil {
		t.Fatal(err)
	}
	waitTurnEnd(t, sess)
	testutil.Spin(t, "the refused title request to release the latch", func() bool {
		sess.titles.mu.Lock()
		defer sess.titles.mu.Unlock()
		return len(sentControlRequests(t, cwd, controlGenerateTitle)) == 1 && !sess.titles.settled
	})
	if _, err := sess.Send(ctx, vendor.Input{Text: "And how big should the bit array be?"}); err != nil {
		t.Fatalf("the session stopped working after a refused title: %v", err)
	}
	testutil.Spin(t, "the second prompt to ask again", func() bool {
		return len(sentControlRequests(t, cwd, controlGenerateTitle)) == 2
	})
}

func TestNullTitleAnswerPublishesNothing(t *testing.T) {
	t.Parallel()
	sess, cwd := startControlSession(t, fakeControlOKConfigDir)
	if _, err := sess.Send(t.Context(), vendor.Input{Text: "please " + fakeNullTitleMarker + " for this one"}); err != nil {
		t.Fatal(err)
	}
	waitTurnEnd(t, sess)
	testutil.Spin(t, "the null answer to release the latch", func() bool {
		sess.titles.mu.Lock()
		defer sess.titles.mu.Unlock()
		return len(sentControlRequests(t, cwd, controlGenerateTitle)) == 1 && !sess.titles.settled
	})
}

// waitTurnEnd reads observations until the turn's end.
func waitTurnEnd(t *testing.T, s *Session) {
	t.Helper()
	for range observationBufferSize {
		if obs := testutil.Await(t, s.Observations()); obs.TurnEnd != nil {
			return
		}
	}
	t.Fatal("the turn did not end")
}
