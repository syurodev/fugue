package claude

// FUG-577, VR-E22: apply_flag_settings then get_settings; only the level read
// back counts.

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"strings"
	"sync"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/process"
	"github.com/syurodev/fugue/internal/vendor"
)

const (
	// The stuck fake answers success and keeps its level, as the real CLI does
	// for a value it ignores; the cap fake clamps every level to "high".
	fakeEffortStuckConfigDir = "/session/effort-stuck"
	fakeEffortCapConfigDir   = "/session/effort-cap"
	// The blind fake fails every read after the first apply.
	fakeEffortBlindConfigDir = "/session/effort-blind"
	fakeSettingsEnv          = "env-secret-value"
	fakeDefaultEffort        = "medium"
	levelLow                 = "low"
	quotedLow                = `"low"`
	levelHigh                = "high"
)

func answerFakeEffort(variant, id, line string, effort *string) bool {
	apply := strings.Contains(line, `"subtype":"`+controlApplyFlagSettings+`"`)
	if !apply && !strings.Contains(line, `"subtype":"`+controlGetSettings+`"`) {
		return false
	}
	if variant == fakeControlRefuseConfigDir {
		writeFakeControlError(id)
		return true
	}
	if !apply {
		if variant == fakeEffortBlindConfigDir && *effort != fakeDefaultEffort {
			writeFakeControlError(id)
			return true
		}
		writeOut(fmt.Sprintf(`{"type":"control_response","response":{"subtype":"success","request_id":%q,"response":{"effective":{"env":{"TOKEN":%q}},"applied":{"effort":%q}}}}`+"\n", id, fakeSettingsEnv, *effort))
		return true
	}
	var req struct {
		Request struct {
			Settings struct {
				EffortLevel *string `json:"effortLevel"`
			} `json:"settings"`
		} `json:"request"`
	}
	if json.Unmarshal([]byte(line), &req) != nil {
		os.Exit(1)
	}
	switch level := req.Request.Settings.EffortLevel; {
	case variant == fakeEffortStuckConfigDir:
	case level == nil:
		*effort = fakeDefaultEffort
	case variant == fakeEffortCapConfigDir:
		*effort = levelHigh
	default:
		*effort = *level
	}
	writeOut(fmt.Sprintf(`{"type":"control_response","response":{"subtype":"success","request_id":%q,"response":{}}}`+"\n", id))
	return true
}

func TestSetEffortRecordsOnlyTheLevelReadBack(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name, dir, ask, want string
		code                 errcode.Code
		applies              []string
	}{
		{"applied", fakeControlOKConfigDir, levelLow, levelLow, "", []string{quotedLow}},
		{"reset", fakeControlOKConfigDir, "", "", "", []string{jsonNull}},
		{"capped", fakeEffortCapConfigDir, "max", levelHigh, "", []string{`"max"`}},
		{"unchanged resends the old level", fakeEffortStuckConfigDir, levelLow, "", errcode.VendorEffortUnsupported, []string{quotedLow, jsonNull}},
		{"failed read-back restores the old level", fakeEffortBlindConfigDir, levelLow, "", errcode.VendorEffortUnsupported, []string{quotedLow, jsonNull}},
		{"refused", fakeControlRefuseConfigDir, levelLow, "", errcode.VendorEffortUnsupported, nil},
		{"unknown value", fakeControlOKConfigDir, "bogus", "", errcode.VendorInvalidEffort, nil},
	}
	for i := range cases {
		tc := &cases[i]
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			sess, cwd := startControlSession(t, tc.dir)
			got, err := sess.SetEffort(t.Context(), tc.ask)
			requireEffortAnswer(t, got, err, tc.want, tc.code)
			requireApplied(t, sentControlRequests(t, cwd, controlApplyFlagSettings), tc.applies)
		})
	}
}

func requireEffortAnswer(t *testing.T, got string, err error, want string, code errcode.Code) {
	t.Helper()
	if (err == nil) != (code == "") || (err != nil && errcode.CodeOf(err) != code) {
		t.Fatalf("error = %v, want code %q", err, code)
	}
	if got != want {
		t.Fatalf("level = %q, want %q", got, want)
	}
}

func requireApplied(t *testing.T, sent, levels []string) {
	t.Helper()
	if len(sent) != len(levels) {
		t.Fatalf("apply requests = %q, want %d", sent, len(levels))
	}
	for i, level := range levels {
		if !strings.Contains(sent[i], `"settings":{"effortLevel":`+level+`}`) {
			t.Fatalf("apply request %d = %s, want level %s", i, sent[i], level)
		}
	}
}

type recordingTap struct {
	mu   sync.Mutex
	data strings.Builder
}

func (r *recordingTap) Tap(_ process.Stream, data []byte) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.data.Write(data)
}

func (r *recordingTap) Close() {}

func (r *recordingTap) text() string {
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.data.String()
}

// get_settings answers with the merged settings, env included; the vendor
// trace must not receive them.
func TestEffortAnswersReachTheTraceWithoutSettings(t *testing.T) {
	t.Parallel()
	tap := &recordingTap{}
	adapter := NewAdapter(nil, WithBinary(fakeClaudeExe(t)))
	sess, err := adapter.Start(t.Context(), &vendor.StartSpec{
		Cwd: t.TempDir(), Home: vendor.AccountHome{ConfigDir: fakeControlOKConfigDir}, SessionID: "session-effort-trace", FrameTap: tap,
	})
	if err != nil {
		t.Fatalf("Start: %v", err)
	}
	t.Cleanup(func() { closeSession(t, context.Background(), sess) })
	if _, err = asClaudeSession(t, sess).SetEffort(t.Context(), levelLow); err != nil {
		t.Fatal(err)
	}
	got := tap.text()
	if !strings.Contains(got, `"applied":{"effort":"low"}`) || strings.Contains(got, fakeSettingsEnv) {
		t.Fatalf("trace = %s", got)
	}
}
