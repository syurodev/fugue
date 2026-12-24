package app

import (
	"bytes"
	"errors"
	"log/slog"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/process"
)

func TestOnlyAStopRecordedUnknownIsLogged(t *testing.T) {
	t.Parallel()
	unknown := func(reason string) process.StopProof {
		return process.StopProof{Status: process.StopProofUnknown, Reason: reason}
	}
	for _, tc := range []struct {
		name   string
		proof  process.StopProof
		err    error
		logged bool
	}{
		{name: "clean uncontained close", proof: unknown(process.ReasonGroupEmpty)},
		{name: "survivors", proof: unknown(process.ReasonGroupNotEmpty), logged: true},
		{name: "close failed", proof: process.StopProof{Status: process.StopProofProved, Reason: process.ReasonCgroupEmpty}, err: errors.ErrUnsupported, logged: true},
	} {
		var out bytes.Buffer
		a := &vendorSessionActor{manager: &VendorSessions{deps: VendorSessionDeps{Logger: slog.New(slog.NewTextHandler(&out, nil))}}}
		a.noteStop(t.Context(), tc.proof, tc.err)
		if logged := strings.Contains(out.String(), "proof_reason="+tc.proof.Reason); logged != tc.logged {
			t.Errorf("%s: logged = %v, want %v: %q", tc.name, logged, tc.logged, out.String())
		}
		// Peer ownership still follows the raw proof, not the recorded one.
		if raw := tc.err == nil && tc.proof.Status == process.StopProofProved; a.stopProved != raw {
			t.Errorf("%s: stopProved = %v, want %v", tc.name, a.stopProved, raw)
		}
	}
}
