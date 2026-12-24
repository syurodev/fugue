package errcode_test

import (
	"context"
	"encoding/json"
	"flag"
	"fmt"
	"maps"
	"os"
	"slices"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// vectorFile is read by the Rust port (core/crates/platform). It lives there so a regenerated
// file runs the Rust gates in CI.
const vectorFile = "../../../core/crates/platform/testdata/errcode.json"

// The kinds of a chain link, as the Rust port reads them.
const (
	kindCoded    = "coded"
	kindUncoded  = "uncoded"
	kindCanceled = "ctx_canceled"
	kindDeadline = "ctx_deadline"
)

// uncoded is an error without a code.
type uncoded string

func (u uncoded) Error() string { return string(u) }

type link struct {
	Kind    string `json:"kind"`
	Code    string `json:"code,omitempty"`
	Message string `json:"message,omitempty"`
	User    bool   `json:"user,omitempty"`
}

type chainVector struct {
	Name          string `json:"name"`
	Chain         []link `json:"chain"`
	Text          string `json:"text"`
	CodeOf        string `json:"code_of"`
	ExposeCode    string `json:"expose_code"`
	ExposeMessage string `json:"expose_message"`
	UserMessage   string `json:"user_message"`
}

type codeVector struct {
	Code   string `json:"code"`
	Public bool   `json:"public"`
}

// build makes the error of a chain, outermost link first.
func build(chain []link) error {
	var err error
	for i := len(chain) - 1; i >= 0; i-- {
		l := chain[i]
		switch {
		case l.Kind == kindCanceled:
			err = context.Canceled
		case l.Kind == kindDeadline:
			err = context.DeadlineExceeded
		case l.Kind == kindUncoded && err == nil:
			err = uncoded(l.Message)
		case l.Kind == kindUncoded:
			err = fmt.Errorf("%s: %w", l.Message, err)
		case l.User:
			err = errcode.NewUser(errcode.Code(l.Code), l.Message)
		case err == nil:
			err = errcode.New(errcode.Code(l.Code), l.Message)
		default:
			err = errcode.Wrap(errcode.Code(l.Code), l.Message, err)
		}
	}
	return err
}

func chains() []chainVector {
	coded := func(code errcode.Code, message string) link {
		return link{Kind: kindCoded, Code: string(code), Message: message, User: false}
	}
	plain := func(message string) link { return link{Kind: kindUncoded, Code: "", Message: message, User: false} }
	user := link{Kind: kindCoded, Code: string(errcode.VendorSessionState), Message: "Start a new session.", User: true}
	canceled := link{Kind: kindCanceled, Code: "", Message: "", User: false}
	deadline := link{Kind: kindDeadline, Code: "", Message: "", User: false}
	named := map[string][]link{
		"public":             {coded(errcode.NotFound, "no such thing")},
		"hidden":             {coded(errcode.Internal, "disk at /private failed")},
		"uncoded":            {plain("open /home/x/key: denied")},
		"wrapped cause":      {coded(errcode.Unavailable, "store"), plain("disk full")},
		"coded under plain":  {plain("handler"), coded(errcode.PermissionDenied, "no")},
		"outer code wins":    {coded(errcode.InvalidArgument, "outer"), coded(errcode.NotFound, "inner")},
		"hidden over public": {coded(errcode.Internal, "outer"), coded(errcode.NotFound, "inner")},
		"context canceled":   {canceled},
		"wrapped deadline":   {plain("wait"), deadline},
		"code over canceled": {coded(errcode.Unavailable, "stopping"), canceled},
		"user":               {user},
		"user under coded":   {coded(errcode.Internal, "resume"), user},
		"user under plain":   {plain("resume"), user},
		"no user message":    {coded(errcode.NotFound, "outer"), coded(errcode.NotFound, "inner")},
	}
	out := make([]chainVector, 0, len(named))
	for _, name := range slices.Sorted(maps.Keys(named)) {
		out = append(out, chainVector{Name: name, Chain: named[name]})
	}
	return out
}

func generateVectors(t *testing.T) []byte {
	t.Helper()
	registry := errcode.Registry()
	codes := make([]codeVector, 0, len(registry))
	for _, e := range registry {
		codes = append(codes, codeVector{Code: string(e.Code), Public: e.Public})
	}
	cases := chains()
	for i := range cases {
		c := &cases[i]
		err := build(c.Chain)
		code, message := errcode.Expose(err)
		c.CodeOf, c.ExposeCode, c.ExposeMessage = string(errcode.CodeOf(err)), string(code), message
		c.UserMessage = errcode.UserMessageOf(err)
		last := c.Chain[len(c.Chain)-1].Kind
		if last != kindCanceled && last != kindDeadline {
			c.Text = err.Error()
		}
	}
	data, err := json.MarshalIndent(map[string]any{"codes": codes, "chains": cases}, "", " ")
	if err != nil {
		t.Fatal(err)
	}
	return append(data, '\n')
}

// Regenerate with -update after a change of the contract.
func TestVectorsForTheRustPortAreCurrent(t *testing.T) {
	t.Parallel()
	got := generateVectors(t)
	if f := flag.Lookup("update"); f != nil && f.Value.String() == "true" {
		if err := os.WriteFile(vectorFile, got, 0o600); err != nil {
			t.Fatal(err)
		}
		return
	}
	want, err := os.ReadFile(vectorFile)
	if err != nil {
		t.Fatal(err)
	}
	if diff := cmp.Diff(string(want), string(got)); diff != "" {
		t.Fatalf("stale vectors, run `go tool task test-pkg PKG='./internal/platform/errcode/ -update' "+
			"RUN=TestVectorsForTheRustPortAreCurrent` (-file +code):\n%s", diff)
	}
}
