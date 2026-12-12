package lang

import (
	"os"
	"testing"

	"go.uber.org/goleak"

	"github.com/syurodev/fugue/internal/testutil/fakelsp"
)

func TestMain(m *testing.M) {
	// The manager tests run this test binary as the language server.
	if fakelsp.MaybeRun(os.Args) {
		os.Exit(0)
	}
	goleak.VerifyTestMain(m)
}
