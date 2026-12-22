package agy

// FUG-577, VR-E22: thought_level through session/set_config_option; the value
// in the answered configOptions is what counts.

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

const (
	fakeEffortConfigDir = "/session/effort"
	// The stuck fake answers success but keeps "high".
	fakeEffortStuckConfigDir = "/session/effort-stuck"
	// The narrow fake's model has no xhigh.
	fakeEffortNarrowConfigDir = "/session/effort-narrow"
	levelLow                  = "low"
	levelTop                  = "xhigh"
	testLevelMedium           = "medium"
	levelOpening              = "high"
)

func fakeThoughtLevel(current string) string {
	return fmt.Sprintf(`{"id":"thought_level","type":"select","currentValue":%q,"options":[{"value":"low"},{"value":"medium"},{"value":"high"},{"value":"xhigh"}]}`, current)
}

func answerFakeSetConfigOption(home string, msg *wireMessage) {
	id := string(msg.ID)
	var p SessionSetConfigOptionParams
	if json.Unmarshal(msg.Params, &p) != nil {
		return
	}
	switch {
	case p.ConfigID != configThoughtLevel:
		writeOut(fmt.Sprintf(`{"jsonrpc":"2.0","id":%s,"result":{"configOptions":[]}}`+"\n", id))
	case p.Value == levelTop && strings.HasPrefix(home, fakeEffortNarrowConfigDir+":"):
		writeOut(fmt.Sprintf(`{"jsonrpc":"2.0","id":%s,"error":{"code":-32602,"message":"vendor-says-secret-detail"}}`+"\n", id))
	case p.Value == "max":
		writeOut(fmt.Sprintf(`{"jsonrpc":"2.0","id":%s,"error":{"code":-32602,"message":"vendor-says-secret-detail"}}`+"\n", id))
	default:
		current := p.Value
		if strings.HasPrefix(home, fakeEffortStuckConfigDir+":") {
			current = "high"
		}
		writeOut(fmt.Sprintf(`{"jsonrpc":"2.0","id":%s,"result":{"configOptions":[%s]}}`+"\n", id, fakeThoughtLevel(current)))
	}
}

func startEffortSession(t *testing.T, dir, resumeID string) (*Session, string) {
	t.Helper()
	log := filepath.Join(t.TempDir(), "rpc.jsonl")
	adapter := newTestAdapter(t, clock.NewFake(testEpoch()))
	sess, err := adapter.Start(t.Context(), &vendor.StartSpec{
		SessionID: "fugue-sess-effort", Cwd: t.TempDir(), ResumeSessionID: resumeID,
		Home: vendor.AccountHome{ConfigDir: dir + ":" + log}, HostEnv: adapter.HostEnv,
	})
	if err != nil {
		t.Fatalf("Start: %v", err)
	}
	typed, ok := sess.(*Session)
	if !ok {
		t.Fatalf("expected *Session, got %T", sess)
	}
	t.Cleanup(func() {
		if _, closeErr := typed.Close(t.Context(), vendor.CloseUserRequest); closeErr != nil {
			t.Errorf("Close: %v", closeErr)
		}
	})
	return typed, log
}

func thoughtLevelRequests(t *testing.T, log string) []string {
	t.Helper()
	raw, err := os.ReadFile(filepath.Clean(log))
	if err != nil {
		t.Fatal(err)
	}
	var out []string
	for _, line := range strings.Split(string(raw), "\n") {
		if strings.Contains(line, `"configId":"thought_level"`) {
			out = append(out, line)
		}
	}
	return out
}

func TestSetEffortReadsTheAnsweredValueAndAutoRestoresTheOpeningOne(t *testing.T) {
	t.Parallel()
	sess, log := startEffortSession(t, fakeEffortConfigDir, "")
	if got := sess.AvailableEfforts(); !slices.Equal(got, []string{levelLow, testLevelMedium, levelOpening, levelTop}) {
		t.Fatalf("available = %q", got)
	}
	for _, want := range []string{levelLow, ""} {
		if got, err := sess.SetEffort(t.Context(), want); err != nil || got != want {
			t.Fatalf("SetEffort(%q) = (%q, %v)", want, got, err)
		}
	}
	sent := thoughtLevelRequests(t, log)
	if len(sent) != 2 || !strings.Contains(sent[0], `"value":"low"`) || !strings.Contains(sent[1], `"value":"high"`) {
		t.Fatalf("thought_level requests = %q", sent)
	}
}

func TestSetEffortRefusals(t *testing.T) {
	t.Parallel()
	stuck, _ := startEffortSession(t, fakeEffortStuckConfigDir, "")
	_, err := stuck.SetEffort(t.Context(), levelLow)
	if errcode.CodeOf(err) != errcode.VendorEffortUnsupported {
		t.Fatalf("unchanged value: %v", err)
	}
	sess, _ := startEffortSession(t, fakeEffortConfigDir, "")
	_, err = sess.SetEffort(t.Context(), "max")
	if errcode.CodeOf(err) != errcode.VendorEffortUnsupported || strings.Contains(err.Error(), "secret") {
		t.Fatalf("vendor refusal: %v", err)
	}
	// A loaded session never learned the opening value, so Auto is refused.
	loaded, log := startEffortSession(t, fakeEffortConfigDir, "0190c2a4-0000-7000-8000-000000000001")
	_, err = loaded.SetEffort(t.Context(), "")
	if errcode.CodeOf(err) != errcode.VendorEffortUnsupported || loaded.AutoEffortAvailable() || !sess.AutoEffortAvailable() {
		t.Fatalf("auto on a loaded session: %v", err)
	}
	if sent, readErr := os.ReadFile(filepath.Clean(log)); readErr != nil || strings.Contains(string(sent), configThoughtLevel) {
		t.Fatalf("auto reached the vendor: %v", readErr)
	}
}

func startWithXHigh(t *testing.T, resumeID string) (vendor.Session, error) {
	t.Helper()
	adapter := newTestAdapter(t, clock.NewFake(testEpoch()))
	sess, err := adapter.Start(t.Context(), &vendor.StartSpec{
		SessionID: "fugue-sess-narrow", Cwd: t.TempDir(), ResumeSessionID: resumeID, Effort: levelTop,
		Home:    vendor.AccountHome{ConfigDir: fakeEffortNarrowConfigDir + ":" + filepath.Join(t.TempDir(), "rpc.jsonl")},
		HostEnv: adapter.HostEnv,
	})
	if err != nil {
		return nil, fmt.Errorf("start: %w", err)
	}
	t.Cleanup(func() {
		if _, closeErr := sess.Close(t.Context(), vendor.CloseUserRequest); closeErr != nil {
			t.Errorf("Close: %v", closeErr)
		}
	})
	return sess, nil
}

func TestAnEffortTheModelLacks(t *testing.T) {
	t.Parallel()
	_, err := startWithXHigh(t, "")
	if errcode.CodeOf(err) != errcode.VendorInvalidProfile || strings.Contains(err.Error(), "secret") {
		t.Fatalf("new session: %v, want an invalid profile", err)
	}
	sess, err := startWithXHigh(t, "0190c2a4-0000-7000-8000-000000000002")
	if err != nil {
		t.Fatalf("resume: %v", err)
	}
	dropper, ok := sess.(vendor.EffortDropper)
	if !ok || !dropper.EffortDropped() {
		t.Fatal("the resume did not report the dropped effort")
	}
}
