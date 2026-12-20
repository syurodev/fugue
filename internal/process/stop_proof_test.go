package process

import "testing"

// TestTreeConfirmedGone pins the reasons Stop and Reap record only after they
// verified the whole tree empty: without a verified cgroup those outcomes
// carry StopProofUnknown, so callers resume on them (FUG-195); every unverified
// or abnormal outcome must fail closed.
func TestTreeConfirmedGone(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		name  string
		proof StopProof
		want  bool
	}{
		{name: "group empty", proof: StopProof{Status: StopProofUnknown, Reason: ReasonGroupEmpty}, want: true},
		{name: "scope unavailable", proof: StopProof{Status: StopProofUnknown, Reason: ReasonScopeUnavailable}, want: true},
		{name: "scope unverified", proof: StopProof{Status: StopProofUnknown, Reason: ReasonScopeUnverified}, want: true},
		{name: "proved cgroup empty", proof: StopProof{Status: StopProofProved, Reason: ReasonCgroupEmpty}, want: true},
		{name: "group not empty", proof: StopProof{Status: StopProofUnknown, Reason: ReasonGroupNotEmpty}, want: false},
		{name: "kill failed", proof: StopProof{Status: StopProofUnknown, Reason: ReasonKillFailed}, want: false},
		{name: "pipe held open", proof: StopProof{Status: StopProofUnknown, Reason: ReasonPipeHeldOpen}, want: false},
		{name: "context canceled", proof: StopProof{Status: StopProofUnknown, Reason: ReasonContextCanceled}, want: false},
		{name: "identity mismatch", proof: StopProof{Status: StopProofUnknown, Reason: ReasonIdentityMismatch}, want: false},
		{name: "interrupt failed", proof: StopProof{Status: StopProofUnknown, Reason: ReasonInterruptFailed}, want: false},
		{name: "windows unsupported", proof: StopProof{Status: StopProofUnknown, Reason: ReasonWindowsUnsupported}, want: false},
		{name: "empty proof", proof: StopProof{}, want: false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			if got := TreeConfirmedGone(tc.proof); got != tc.want {
				t.Fatalf("TreeConfirmedGone(%+v) = %v, want %v", tc.proof, got, tc.want)
			}
		})
	}
}
