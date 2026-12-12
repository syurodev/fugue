package fakelsp

import (
	"bytes"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
)

func frame(body string) string {
	return "Content-Length: " + strconv.Itoa(len(body)) + "\r\n\r\n" + body
}

const (
	initMsg   = `{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}`
	initedMsg = `{"jsonrpc":"2.0","method":"initialized","params":{}}`
	defMsg    = `{"jsonrpc":"2.0","id":2,"method":"textDocument/definition","params":{}}`
	openMsg   = `{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///a.go","version":3,"text":"SECRET"}}}`
	changeMsg = `{"jsonrpc":"2.0","method":"textDocument/didChange","params":{"textDocument":{"uri":"file:///a.go","version":4},"contentChanges":[{"text":"CHANGED"}]}}`
	closeMsg  = `{"jsonrpc":"2.0","method":"textDocument/didClose","params":{"textDocument":{"uri":"file:///a.go"}}}`
	shutMsg   = `{"jsonrpc":"2.0","id":3,"method":"shutdown"}`
	exitMsg   = `{"jsonrpc":"2.0","method":"exit"}`
)

// play runs one server over the messages and returns its exit code, what it wrote and its stderr.
func play(t *testing.T, mode, result string, messages ...string) (code int, out, stderr string) {
	t.Helper()
	var in strings.Builder
	for _, m := range messages {
		in.WriteString(frame(m))
	}
	var o, e bytes.Buffer
	code = serve(mode, result, strings.NewReader(in.String()), &o, &e)
	return code, o.String(), e.String()
}

func resultFile(t *testing.T, answer string) string {
	t.Helper()
	file := filepath.Join(t.TempDir(), "result.json")
	if answer != "" {
		if err := os.WriteFile(file, []byte(answer), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	return file
}

func TestNormalAnswersTheHandshakeDefinitionAndExit(t *testing.T) {
	t.Parallel()
	file := resultFile(t, `[{"uri":"file:///x.go"}]`)
	code, out, _ := play(t, Normal, file, initMsg, initedMsg, openMsg, changeMsg, closeMsg, defMsg, shutMsg, exitMsg)
	if code != 0 {
		t.Fatalf("exit code = %d", code)
	}
	for _, want := range []string{`"definitionProvider":true`, `"id":2,"result":[{"uri":"file:///x.go"}]`, `"id":3,"result":null`} {
		if !strings.Contains(out, want) {
			t.Errorf("output lacks %s:\n%s", want, out)
		}
	}
	log, err := os.ReadFile(LogPath(file))
	if err != nil || string(log) != "textDocument/didOpen 3\ntextDocument/didChange 4\ntextDocument/didClose 0\n" {
		t.Fatalf("log = %q, %v", log, err)
	}
	if _, err := os.Stat(ExitedPath(file)); err != nil {
		t.Fatalf("no exit marker: %v", err)
	}
}

func TestADefinitionWithNoResultFileIsNull(t *testing.T) {
	t.Parallel()
	_, out, _ := play(t, Normal, resultFile(t, ""), defMsg)
	if !strings.Contains(out, `"result":null`) {
		t.Fatalf("output = %s", out)
	}
}

func TestEndsWhenItsInputEndsOrIsBroken(t *testing.T) {
	t.Parallel()
	for name, input := range map[string]string{
		"empty":          "",
		"not json":       frame("nope"),
		"no length":      "X: 1\r\n\r\n",
		"bad length":     "Content-Length: x\r\n\r\n",
		"short body":     "Content-Length: 50\r\n\r\nab",
		"header cut off": "Content-Length: 5\r\n",
	} {
		var o, e bytes.Buffer
		if code := serve(Normal, resultFile(t, ""), strings.NewReader(input), &o, &e); code != 0 {
			t.Errorf("%s: exit code = %d, want 0", name, code)
		}
	}
}

func TestCrashAndDeathModesExitWithTheirCodes(t *testing.T) {
	t.Parallel()
	if code, out, _ := play(t, CrashOnStart, resultFile(t, "")); code != 7 || out != "" {
		t.Fatalf("crash on start = %d, %q", code, out)
	}
	if code, _, _ := play(t, DieAfterInit, resultFile(t, ""), initMsg, initedMsg, defMsg); code != 9 {
		t.Fatalf("die after init = %d", code)
	}
}

func TestHangOversizeAndMalformedAnswerBadly(t *testing.T) {
	t.Parallel()
	if _, out, _ := play(t, Hang, resultFile(t, ""), defMsg); strings.Contains(out, `"id":2`) {
		t.Fatalf("hang answered: %s", out)
	}
	if _, out, _ := play(t, Oversize, resultFile(t, ""), defMsg); out != "Content-Length: 104857600\r\n\r\n" {
		t.Fatalf("oversize wrote %q", out)
	}
	if _, out, _ := play(t, Malformed, resultFile(t, ""), defMsg); !strings.HasPrefix(out, "Content-Type: x") {
		t.Fatalf("malformed wrote %q", out)
	}
}

func TestApplyEditAsksTheHostAndRecordsItsReplies(t *testing.T) {
	t.Parallel()
	file := resultFile(t, "[]")
	reply1 := `{"jsonrpc":"2.0","id":9001,"result":{"applied":false}}`
	reply2 := `{"jsonrpc":"2.0","id":9002,"error":{"code":-32601}}`
	_, out, _ := play(t, ApplyEdit, file, defMsg, reply1, reply2)
	for _, want := range []string{"workspace/applyEdit", "window/showMessageRequest", `"id":2,"result":[]`} {
		if !strings.Contains(out, want) {
			t.Errorf("output lacks %s", want)
		}
	}
	replies, err := os.ReadFile(ReplyPath(file))
	if err != nil || !strings.Contains(string(replies), `"applied":false`) || !strings.Contains(string(replies), "-32601") {
		t.Fatalf("replies = %q, %v", replies, err)
	}
	// With no reply to read, the server ends instead of answering.
	if code, _, _ := play(t, ApplyEdit, resultFile(t, "[]"), defMsg); code != 0 {
		t.Fatalf("exit code without replies = %d", code)
	}
}

func TestChattySendsDocumentTextWhereItMustNotBeLogged(t *testing.T) {
	t.Parallel()
	_, out, stderr := play(t, Chatty, resultFile(t, ""), openMsg, changeMsg, defMsg)
	if !strings.Contains(stderr, "document text: SECRET") || !strings.Contains(stderr, "document text: CHANGED") {
		t.Fatalf("stderr = %q", stderr)
	}
	if !strings.Contains(out, "window/logMessage") || !strings.Contains(out, "secret-source-text") {
		t.Fatalf("output = %s", out)
	}
}

type failingWriter struct{}

func (failingWriter) Write([]byte) (int, error) { return 0, os.ErrClosed }

func TestAServerThatCannotWriteEnds(t *testing.T) {
	t.Parallel()
	in := strings.NewReader(frame(initMsg))
	if code := serve(Normal, resultFile(t, ""), in, failingWriter{}, failingWriter{}); code != 1 {
		t.Fatalf("exit code = %d, want 1", code)
	}
	in = strings.NewReader(frame(openMsg))
	if code := serve(Chatty, resultFile(t, ""), in, &bytes.Buffer{}, failingWriter{}); code != 1 {
		t.Fatalf("exit code with a broken stderr = %d, want 1", code)
	}
}

func TestAServerThatCannotRecordEnds(t *testing.T) {
	t.Parallel()
	file := filepath.Join(t.TempDir(), "missing-dir", "result.json")
	if code, _, _ := play(t, Normal, file, openMsg); code != 1 {
		t.Fatalf("exit code = %d, want 1", code)
	}
}

func TestMaybeRunIgnoresOtherArguments(t *testing.T) {
	t.Parallel()
	if MaybeRun([]string{"test", "-test.v"}) || MaybeRun([]string{"test", Flag, Normal}) {
		t.Fatal("ran without a full argument list")
	}
	if got := Args(Hang, "r"); len(got) != 3 || got[0] != Flag {
		t.Fatalf("args = %v", got)
	}
}
