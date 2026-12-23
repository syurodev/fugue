package transcript

import (
	"strings"
	"time"
)

// The row projection (GPUI G.1, FUG-394): the host decides how stored transcript items read as rows, so a
// client only draws. These types are the projection's input: the few fields of an item that carry meaning,
// copied by internal/app from the stored metadata and the redacted display view.

// RowMeta is the metadata the projection reads.
type RowMeta struct {
	Tool, Status, ChangeKind, RequestKind, Decision string
	Code, Level, ReasoningState, TaskID, Model      string
	// Resumes is the subagent item a SendMessage call brought back; empty on every other item.
	Resumes                                  string
	ExitCode                                 *int
	DurationMillis, LinesAdded, LinesRemoved int64
	StepCount, InputTokens, OutputTokens     int64
	FilesAdded, FilesModified                int64
	FilesDeleted, FilesRenamed               int64
	Background, Overlapped                   bool
	// Origin is who wrote a user message (user, lead, fugue, vendor), WorkerID the agy worker that ran a tool,
	// CurrentStep the 1-based step of a plan in progress (0 for none).
	Origin, WorkerID string
	CurrentStep      int64
}

// RowHook is the redacted name, event and result of one hook run.
type RowHook struct {
	Name, Event, Outcome string
	ExitCode             int
	Answered             bool
}

// RowView is the display view the projection reads.
type RowView struct {
	Text, Title, Input, Link string
	Files                    []FileSummary
	// Steps is the redacted step list of a plan.
	Steps    []string
	Hook     *RowHook
	ExitCode *int
	// Truncated and OmittedBytes carry the display cut the view already made of its text (FUG-410).
	Truncated    bool
	OmittedBytes int64
}

// RowItem is one stored item at its latest revision. Streaming is true while the host holds a live delta
// for it; the view then is the delta's, as a client draws it.
type RowItem struct {
	ID, TurnID string
	// TurnOrigin is who started the item's turn (fugue or vendor).
	TurnOrigin           string
	Kind                 Kind
	Sequence, Revision   uint64
	CreatedAt, UpdatedAt time.Time
	Streaming            bool
	Locked               bool
	Meta                 RowMeta
	View                 RowView
}

// ParseRowTime reads a stored RFC 3339 timestamp; an unreadable one is the zero time, which the
// projection treats as unknown.
func ParseRowTime(text string) time.Time {
	parsed, err := time.Parse(time.RFC3339Nano, text)
	if err != nil {
		return time.Time{}
	}
	return parsed
}

func first(values ...string) string {
	for _, value := range values {
		if trimmed := strings.TrimSpace(value); trimmed != "" {
			return trimmed
		}
	}
	return ""
}

// FormatDuration is the shared wording of a duration: "850ms", "12s", "2m 5s".
func FormatDuration(millis int64) string {
	if millis < 1000 {
		return itoa(max(1, millis)) + "ms"
	}
	seconds := (millis + 500) / 1000
	if seconds < 60 {
		return itoa(seconds) + "s"
	}
	return itoa(seconds/60) + "m " + itoa(seconds%60) + "s"
}

// FormatTokenCount words a token count: "950", "27.5k", "1.2M".
func FormatTokenCount(tokens int64) string {
	switch {
	case tokens <= 0:
		return "0"
	case tokens >= 1_000_000:
		return trimTenth(float64(tokens)/1_000_000) + "M"
	case tokens >= 1000:
		return trimTenth(float64(tokens)/1000) + "k"
	default:
		return itoa(tokens)
	}
}

// Item statuses the projection reads.
const (
	statusRunning   = "running"
	statusPending   = "pending"
	statusWaiting   = "waiting"
	statusFailed    = "failed"
	statusDenied    = "denied"
	statusSucceeded = "succeeded"
	codeHook        = "hook"
	labelThinking   = "Thinking…"
)
