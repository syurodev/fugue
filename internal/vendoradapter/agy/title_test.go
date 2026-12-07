package agy

import "testing"

func infoLine(update string) string {
	return `{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":` + update + `}}`
}

// session_info_update carries the session's title: sanitised to one line, an
// update without one changes nothing, and no record or notice is produced.
func TestSessionInfoUpdateIsTheSessionTitle(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name, update, want string
	}{
		{"titled", `{"sessionUpdate":"session_info_update","title":"Swarm File Creation Task"}`, "Swarm File Creation Task"},
		{"multi-line", `{"sessionUpdate":"session_info_update","title":"Swarm\nFile\u0000 Creation"}`, "Swarm File Creation"},
		{"no title", `{"sessionUpdate":"session_info_update"}`, ""},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			n := NewNormalizer("s1")
			n.BeginTurn("t1", "")
			obs, err := n.Normalize([]byte(infoLine(tt.update)))
			if err != nil {
				t.Fatal(err)
			}
			if obs.Title != tt.want || len(obs.Records) != 0 || obs.TurnEnd != nil {
				t.Fatalf("obs = %+v, want only title %q", obs, tt.want)
			}
		})
	}
}
