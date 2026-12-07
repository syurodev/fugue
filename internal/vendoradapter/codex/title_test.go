package codex

import "testing"

// thread/name/updated is the session's title: sanitised to one line, a null
// name leaves the title alone and a frame without a thread id is unsupported.
func TestThreadNameUpdatedIsTheSessionTitle(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name      string
		line      string
		wantTitle string
		wantNote  bool
	}{
		{"named", `{"method":"thread/name/updated","params":{"threadId":"th-1","threadName":"Fix the login bug"}}`, "Fix the login bug", false},
		{"multi-line and padded", `{"method":"thread/name/updated","params":{"threadId":"th-1","threadName":"  Fix\n the\tlogin   bug \u0007"}}`, "Fix the login bug", false},
		{"markdown stays text", `{"method":"thread/name/updated","params":{"threadId":"th-1","threadName":"**bold** [l](u)"}}`, "**bold** [l](u)", false},
		{"cleared", `{"method":"thread/name/updated","params":{"threadId":"th-1","threadName":null}}`, "", false},
		{"blank", `{"method":"thread/name/updated","params":{"threadId":"th-1","threadName":" \n "}}`, "", false},
		{"no thread id", `{"method":"thread/name/updated","params":{"threadName":"x"}}`, "", true},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			n := NewNormalizer("s1")
			obs := feed(t, n, tt.line)
			if obs.Title != tt.wantTitle {
				t.Fatalf("title = %q, want %q", obs.Title, tt.wantTitle)
			}
			if (len(obs.Records) > 0) != tt.wantNote {
				t.Fatalf("records = %+v, want notice %v", obs.Records, tt.wantNote)
			}
		})
	}
}
