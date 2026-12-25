package hostapi

import (
	"encoding/json"
	"flag"
	"os"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// connectVectorFile is read by the Rust port of connectCode
// (core/crates/hostd/src/errors.rs).
const connectVectorFile = "../../core/crates/hostd/testdata/connect_codes.json"

// Regenerate with -update after a change of connectCode or of the registry.
func TestConnectCodesForTheRustPortAreCurrent(t *testing.T) {
	t.Parallel()
	codes := map[string]string{}
	for _, e := range errcode.Registry() {
		if e.Code.IsPublic() {
			codes[string(e.Code)] = connectCode(e.Code).String()
		}
	}
	got, err := json.MarshalIndent(codes, "", " ")
	if err != nil {
		t.Fatal(err)
	}
	got = append(got, '\n')
	if f := flag.Lookup("update"); f != nil && f.Value.String() == "true" {
		if err := os.WriteFile(connectVectorFile, got, 0o600); err != nil {
			t.Fatal(err)
		}
		return
	}
	want, err := os.ReadFile(connectVectorFile)
	if err != nil {
		t.Fatal(err)
	}
	if diff := cmp.Diff(string(want), string(got)); diff != "" {
		t.Fatalf("stale vectors, run `go tool task test-pkg PKG='./internal/hostapi/ -update' "+
			"RUN=TestConnectCodesForTheRustPortAreCurrent` (-file +code):\n%s", diff)
	}
}
