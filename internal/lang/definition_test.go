package lang

import (
	"context"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/fakelsp"
)

func wantCode(t *testing.T, err error, want errcode.Code) {
	t.Helper()
	var coded *errcode.Error
	if !errors.As(err, &coded) || coded.Code() != want {
		t.Fatalf("error = %v, want code %s", err, want)
	}
}

// TestDefinitionOpensALocationInsideTheRoot is FE-E05 for a location in a
// root: the answer names the root, the root-relative path and the position.
func TestDefinitionOpensALocationInsideTheRoot(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	e.setResult(jsonLocation(filepath.Join(e.root, "pkg", "util.go"), 41, 6))

	got, err := e.definition(testWorkspace)
	if err != nil {
		t.Fatal(err)
	}
	want := Location{Inside: true, RootName: testRoot, Path: "pkg/util.go", Abs: filepath.Join(e.root, "pkg", "util.go"), Line: 41, Character: 6}
	if len(got) != 1 || got[0] != want {
		t.Fatalf("locations = %+v, want [%+v]", got, want)
	}
}

// TestDefinitionFiltersWhatTheServerReturns is FE-E05 for untrusted locations:
// a location outside every root is kept for a read-only open, and everything
// the path rules or the URI rules refuse never reaches the app.
func TestDefinitionFiltersWhatTheServerReturns(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	stdlib := "/usr/local/go/src/fmt/print.go"
	links := []string{
		jsonLocation(filepath.Join(e.root, "a.go"), 1, 2),
		jsonLocation(stdlib, 3, 4),
		jsonLocation(filepath.Join(e.root, ".git", "config"), 0, 0),
		`{"uri":"https://example.com/x.go","range":{"start":{"line":1,"character":1}}}`,
		`{"uri":"file://remote-host/etc/passwd","range":{"start":{"line":1,"character":1}}}`,
		`{"uri":"file:///etc/pass%00wd","range":{"start":{"line":1,"character":1}}}`,
		`{"uri":"relative/x.go","range":{"start":{"line":1,"character":1}}}`,
		`{"uri":"file:///x.go","range":{"start":{"line":-1,"character":1}}}`,
		`{"targetUri":"file://` + filepath.Join(e.root, "link.go") + `","targetSelectionRange":{"start":{"line":9,"character":8}}}`,
		jsonLocation(filepath.Join(e.root, "a.go"), 1, 2),
		`"not a location"`,
	}
	e.setResult("[" + strings.Join(links, ",") + "]")

	got, err := e.definition(testWorkspace)
	if err != nil {
		t.Fatal(err)
	}
	want := []Location{
		{Inside: true, RootName: testRoot, Path: "a.go", Abs: filepath.Join(e.root, "a.go"), Line: 1, Character: 2},
		{Abs: stdlib, Line: 3, Character: 4},
		{Inside: true, RootName: testRoot, Path: "link.go", Abs: filepath.Join(e.root, "link.go"), Line: 9, Character: 8},
	}
	if len(got) != len(want) {
		t.Fatalf("locations = %+v, want %+v", got, want)
	}
	for i := range want {
		if got[i] != want[i] {
			t.Errorf("location %d = %+v, want %+v", i, got[i], want[i])
		}
	}
}

func TestDefinitionBoundsTheNumberOfLocations(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	list := make([]string, 0, MaxLocations*2)
	for i := range MaxLocations * 2 {
		list = append(list, jsonLocation(filepath.Join(e.root, "many.go"), i, 0))
	}
	e.setResult("[" + strings.Join(list, ",") + "]")

	got, err := e.definition(testWorkspace)
	if err != nil || len(got) != MaxLocations {
		t.Fatalf("got %d locations (err %v), want %d", len(got), err, MaxLocations)
	}
}

func TestDefinitionAnswersNothingForNullAndForAServerError(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	e.setResult("null")
	if got, err := e.definition(testWorkspace); err != nil || len(got) != 0 {
		t.Fatalf("null result = (%v, %v), want an empty answer", got, err)
	}
	e = newEnv(t, withMode(fakelsp.Chatty))
	if got, err := e.definition(testWorkspace); err != nil || len(got) != 0 {
		t.Fatalf("server error = (%v, %v), want an empty answer, not a failed server", got, err)
	}
}

func TestDefinitionRejectsNegativePositions(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	if _, err := e.m.Definition(t.Context(), e.ref(testWorkspace), -1, 0); err == nil {
		t.Fatal("a negative line was accepted")
	}
	if got := e.tableSize(); got != 0 {
		t.Fatalf("%d servers after a refused request, want none", got)
	}
}

// TestApplyEditAndOtherServerRequestsAreRefused is FE-E05 for server-to-client
// requests: workspace/applyEdit gets applied=false, every other request an
// error, and no file changes.
func TestApplyEditAndOtherServerRequestsAreRefused(t *testing.T) {
	t.Parallel()
	e := newEnv(t, withMode(fakelsp.ApplyEdit))
	e.setResult("[" + jsonLocation(filepath.Join(e.root, "a.go"), 0, 0) + "]")
	before, err := os.ReadFile(filepath.Join(e.root, testMainGo))
	if err != nil {
		t.Fatal(err)
	}

	got, err := e.definition(testWorkspace)
	if err != nil || len(got) != 1 {
		t.Fatalf("definition after the refusals = (%v, %v)", got, err)
	}
	edit, show := e.replies()
	if edit.ID != 9001 || edit.Result.Applied == nil || *edit.Result.Applied {
		t.Fatalf("applyEdit reply = %+v, want applied=false", edit)
	}
	if show.ID != 9002 || show.Error == nil || show.Error.Code != codeMethodNotFound {
		t.Fatalf("showMessageRequest reply = %+v, want a method-not-found error", show)
	}
	after, err := os.ReadFile(filepath.Join(e.root, testMainGo))
	if err != nil || string(after) != string(before) {
		t.Fatalf("a file changed: %q -> %q (%v)", before, after, err)
	}
}

type hostReply struct {
	ID     int `json:"id"`
	Result struct {
		Applied *bool `json:"applied"`
	} `json:"result"`
	Error *struct {
		Code int `json:"code"`
	} `json:"error"`
}

// replies reads the host's answers to the two requests the fake server sent.
func (e *env) replies() (edit, show hostReply) {
	e.t.Helper()
	raw, err := os.ReadFile(fakelsp.ReplyPath(e.result))
	if err != nil {
		e.t.Fatal(err)
	}
	lines := strings.Split(strings.TrimSpace(string(raw)), "\n")
	if len(lines) != 2 {
		e.t.Fatalf("replies = %q", lines)
	}
	if json.Unmarshal([]byte(lines[0]), &edit) != nil || json.Unmarshal([]byte(lines[1]), &show) != nil {
		e.t.Fatalf("replies are not JSON: %q", lines)
	}
	return edit, show
}

// TestAnOversizedMessageEndsTheConnection pins the Content-Length cap: the host
// does not read a 100 MiB body, it fails the request and counts a death.
func TestAnOversizedMessageEndsTheConnection(t *testing.T) {
	t.Parallel()
	e := newEnv(t, withMode(fakelsp.Oversize))
	_, err := e.definition(testWorkspace)
	wantCode(t, err, errcode.LangServerFailed)
	testutil.Poll(t, "the death is recorded", func() bool { return e.deathCount() == 1 })
	if !strings.Contains(e.logText(), "message_too_large") {
		t.Fatalf("the log does not name the failure kind:\n%s", e.logText())
	}
}

func TestAMalformedFrameEndsTheConnection(t *testing.T) {
	t.Parallel()
	e := newEnv(t, withMode(fakelsp.Malformed))
	_, err := e.definition(testWorkspace)
	wantCode(t, err, errcode.LangServerFailed)
}

// TestDefinitionTimesOutAfterFiveSeconds drives the 5 s limit on the fake clock.
func TestDefinitionTimesOutAfterFiveSeconds(t *testing.T) {
	t.Parallel()
	e := newEnv(t, withMode(fakelsp.Hang))
	done := make(chan error, 1)
	supervise.Go(t.Context(), "test.definition", func(ctx context.Context) error {
		_, err := e.definitionCtx(ctx, testWorkspace)
		done <- err
		return nil
	})
	testutil.Poll(t, "the server is ready", func() bool { return e.m.stateOf(testWorkspace, "go") == StateReady })
	e.waitTimers(2) // the request deadline and the idle timer
	e.clk.Advance(RequestTimeout)
	wantCode(t, testutil.Await(t, done), errcode.LangTimeout)
}
