//go:build !unix

package process

import "testing"

// TestTreeConfirmedGoneFailsClosed pins that off unix only an explicitly proved
// status certifies a tree gone; the windows_unsupported outcome never does.
func TestTreeConfirmedGoneFailsClosed(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		name  string
		proof StopProof
		want  bool
	}{
		{name: "unsupported", proof: StopProof{Status: StopProofUnknown, Reason: "windows_unsupported"}, want: false},
		{name: "unknown with group empty text", proof: StopProof{Status: StopProofUnknown, Reason: "group_empty"}, want: false},
		{name: "empty proof", proof: StopProof{}, want: false},
		{name: "proved", proof: StopProof{Status: StopProofProved}, want: true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			if got := TreeConfirmedGone(tc.proof); got != tc.want {
				t.Fatalf("TreeConfirmedGone(%+v) = %v, want %v", tc.proof, got, tc.want)
			}
		})
	}
}
