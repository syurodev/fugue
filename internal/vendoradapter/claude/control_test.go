package claude

// FUG-187: the set_model and get_context_usage control requests of a running
// Claude session. The requests ride the controlWaiters routing of the
// permission mode, wait on the vendor's own answer and never echo its error
// text; a refused or unparseable model never reaches stdin.

import (
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

// startControlSession starts a session on a control fake and returns it with
// the working directory the fake records its stdin in.
func startControlSession(t *testing.T, configDir string) (*Session, string) {
	t.Helper()
	cwd := t.TempDir()
	adapter := NewAdapter(nil, WithBinary(fakeClaudeExe(t)))
	sess, err := adapter.Start(t.Context(), &vendor.StartSpec{
		Cwd: cwd, Home: vendor.AccountHome{ConfigDir: configDir}, SessionID: "session-test-control",
	})
	if err != nil {
		t.Fatalf("Start: %v", err)
	}
	t.Cleanup(func() { closeSession(t, t.Context(), sess) })
	return asClaudeSession(t, sess), cwd
}

// sentControlRequests reads the fake's recorded stdin lines of one subtype.
func sentControlRequests(t *testing.T, cwd, subtype string) []string {
	t.Helper()
	raw, err := os.ReadFile(filepath.Clean(filepath.Join(cwd, fakeControlStdinFile)))
	if err != nil {
		t.Fatal(err)
	}
	var out []string
	for _, line := range strings.Split(strings.TrimSpace(string(raw)), "\n") {
		if strings.Contains(line, `"subtype":"`+subtype+`"`) {
			out = append(out, line)
		}
	}
	return out
}

const fakeControlCategoryMessages = "Messages"

func TestSetModelSendsTheRequestAndSucceeds(t *testing.T) {
	t.Parallel()
	sess, cwd := startControlSession(t, fakeControlOKConfigDir)
	if err := sess.SetModel(t.Context(), fakeControlModel); err != nil {
		t.Fatal(err)
	}
	requests := sentControlRequests(t, cwd, controlSetModel)
	if len(requests) != 1 || !strings.Contains(requests[0], `"request":{"subtype":"set_model","model":"`+fakeControlModel+`"}`) {
		t.Fatalf("set_model requests = %q, want exactly one carrying the model", requests)
	}
}

// TestSetModelEmptyResetsToTheDefault pins the vendor's own reset semantics:
// the empty model omits the field instead of sending a blank name.
func TestSetModelEmptyResetsToTheDefault(t *testing.T) {
	t.Parallel()
	sess, cwd := startControlSession(t, fakeControlOKConfigDir)
	if err := sess.SetModel(t.Context(), ""); err != nil {
		t.Fatal(err)
	}
	requests := sentControlRequests(t, cwd, controlSetModel)
	if len(requests) != 1 || strings.Contains(requests[0], `"model"`) {
		t.Fatalf("reset requests = %q, want exactly one without a model field", requests)
	}
}

func TestSetModelRefusesInvalidModelsBeforeWriting(t *testing.T) {
	t.Parallel()
	sess, cwd := startControlSession(t, fakeControlOKConfigDir)
	for _, model := range []string{listingMCPFlag, "bad model", "model\n", " ", strings.Repeat("x", maxModelLength+1)} {
		err := sess.SetModel(t.Context(), model)
		if got := errcode.CodeOf(err); got != errcode.InvalidArgument {
			t.Fatalf("model %q: error code = %q, want invalid_argument (err: %v)", model, got, err)
		}
	}
	if requests := sentControlRequests(t, cwd, controlSetModel); len(requests) != 0 {
		t.Fatalf("a refused model reached the vendor: %q", requests)
	}
}

func TestSetModelRefusalFailsTypedWithoutLeaking(t *testing.T) {
	t.Parallel()
	sess, _ := startControlSession(t, fakeControlRefuseConfigDir)
	err := sess.SetModel(t.Context(), fakeControlModel)
	if got := errcode.CodeOf(err); got != errcode.FailedPrecondition {
		t.Fatalf("error code = %q, want failed_precondition (err: %v)", got, err)
	}
	if strings.Contains(err.Error(), fakeControlVendorText) {
		t.Fatalf("the vendor's error text leaked: %v", err)
	}
}

func TestContextUsageParsesTheVendorBreakdown(t *testing.T) {
	t.Parallel()
	sess, cwd := startControlSession(t, fakeControlOKConfigDir)
	got, err := sess.ContextUsage(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	want := ContextUsage{
		Model:        fakeControlModel,
		UsedTokens:   48000,
		WindowTokens: 200000,
		Percentage:   24,
		Categories: []ContextUsageCategory{
			{Name: "System prompt", Tokens: 2000},
			{Name: "Tools", Tokens: 11000, Deferred: true},
			{Name: fakeControlCategoryMessages, Tokens: 35000},
		},
		AutoCompactEnabled: true,
		AutoCompactAt:      160000,
	}
	if diff := cmp.Diff(want, got); diff != "" {
		t.Fatalf("context usage (-want +got):\n%s", diff)
	}
	requests := sentControlRequests(t, cwd, controlGetContextUsage)
	if len(requests) != 1 || !strings.Contains(requests[0], `"request":{"subtype":"get_context_usage"}`) {
		t.Fatalf("get_context_usage requests = %q", requests)
	}
}

func TestContextUsageRefusalFailsTypedWithoutLeaking(t *testing.T) {
	t.Parallel()
	sess, _ := startControlSession(t, fakeControlRefuseConfigDir)
	_, err := sess.ContextUsage(t.Context())
	if got := errcode.CodeOf(err); got != errcode.FailedPrecondition {
		t.Fatalf("error code = %q, want failed_precondition (err: %v)", got, err)
	}
	if strings.Contains(err.Error(), fakeControlVendorText) {
		t.Fatalf("the vendor's error text leaked: %v", err)
	}
}

// TestContextUsageWithoutABreakdownFailsTyped pins the older-CLI shape: a
// success answer without numbers is no displayable breakdown and fails typed.
func TestContextUsageWithoutABreakdownFailsTyped(t *testing.T) {
	t.Parallel()
	sess, _ := startControlSession(t, fakeControlEmptyUsageConfigDir)
	_, err := sess.ContextUsage(t.Context())
	if got := errcode.CodeOf(err); got != errcode.FailedPrecondition {
		t.Fatalf("error code = %q, want failed_precondition (err: %v)", got, err)
	}
}

func TestControlRequestsFailClosedOnAClosedSession(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	adapter := NewAdapter(nil, WithBinary(fakeClaudeExe(t)))
	sess, err := adapter.Start(ctx, &vendor.StartSpec{
		Cwd: t.TempDir(), Home: vendor.AccountHome{ConfigDir: fakeControlOKConfigDir}, SessionID: "session-test-control-closed",
	})
	if err != nil {
		t.Fatalf("Start: %v", err)
	}
	claude := asClaudeSession(t, sess)
	closeSession(t, ctx, sess)
	if err := claude.SetModel(ctx, fakeControlModel); !errors.Is(err, vendor.ErrSessionClosed) {
		t.Fatalf("SetModel error = %v, want ErrSessionClosed", err)
	}
	if _, err := claude.ContextUsage(ctx); !errors.Is(err, vendor.ErrSessionClosed) {
		t.Fatalf("ContextUsage error = %v, want ErrSessionClosed", err)
	}
}

// TestContextUsageDerivesTheWindowAndPercentage covers the pure mapping: the
// raw window wins over the effective one, an absent percentage is derived,
// and a row without a name is dropped.
func TestContextUsageDerivesTheWindowAndPercentage(t *testing.T) {
	t.Parallel()
	got := contextUsageOf(&wireControlPayload{
		TotalTokens: 10000,
		MaxTokens:   40000,
		Categories: []wireContextCategory{
			{Name: "", Tokens: 5},
			{Name: fakeControlCategoryMessages, Tokens: 10000},
		},
	})
	want := ContextUsage{
		Model:        "",
		UsedTokens:   10000,
		WindowTokens: 40000,
		Percentage:   25,
		Categories:   []ContextUsageCategory{{Name: fakeControlCategoryMessages, Tokens: 10000}},
	}
	if diff := cmp.Diff(want, *got); diff != "" {
		t.Fatalf("derived usage (-want +got):\n%s", diff)
	}
}

// TestControlPayloadOfRejectsNegativeNumbers pins the untrusted-data guard: a
// payload with negative counts carries no usage and the caller fails typed.
func TestControlPayloadOfRejectsNegativeNumbers(t *testing.T) {
	t.Parallel()
	for _, raw := range []string{
		`{"totalTokens":-1,"rawMaxTokens":200000}`,
		`{"totalTokens":48000,"maxTokens":-200000}`,
	} {
		if payload := controlPayloadOf(json.RawMessage(raw)); payload.usage != nil {
			t.Fatalf("payload %s produced usage %+v, want none", raw, payload.usage)
		}
	}
}
