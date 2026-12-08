package app

import (
	"context"
	"encoding/json"
	"log/slog"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendor"
)

const probeLogTestFutureVersion = "99.0.0"

type stubProbeAdapter struct {
	actorTestAdapter
	probes []vendor.Probe
	idx    int
}

func (s *stubProbeAdapter) Probe(context.Context, vendor.AccountHome) (vendor.Probe, error) {
	p := s.probes[s.idx]
	if s.idx+1 < len(s.probes) {
		s.idx++
	}
	return p, nil
}

// TestVendorProbeLogsOneInfoAndNoVersionWarning pins VR-08 v0.14: any version
// probes as ok, the INFO line carries the version, and nothing warns about it.
func TestVendorProbeLogsOneInfoAndNoVersionWarning(t *testing.T) {
	t.Parallel()
	var buf testutil.SyncBuffer
	logger := slog.New(redact.NewJSONHandler(&buf, slog.LevelDebug))
	ad := &stubProbeAdapter{
		probes: []vendor.Probe{{
			Version:    probeLogTestFutureVersion,
			Login:      vendor.LoginActive,
			Capability: vendor.Capability{Steer: true},
		}},
	}
	svc := &VendorService{
		adapters: map[string]vendor.Adapter{VendorClaude: ad},
		logger:   logger,
	}

	for range 3 {
		views, err := svc.Probe(t.Context(), string(KindApp), []string{VendorClaude})
		if err != nil {
			t.Fatalf("Probe: %v", err)
		}
		if len(views) != 1 || views[0].Outcome != CheckOK || views[0].Version != probeLogTestFutureVersion {
			t.Fatalf("views = %+v, want one ok probe at %s", views, probeLogTestFutureVersion)
		}
	}

	assertProbeLogs(t, buf.String(), 3)
}

func assertProbeLogs(t *testing.T, rawLogs string, wantInfo int) {
	t.Helper()
	var infoCount int
	for _, line := range strings.Split(strings.TrimSpace(rawLogs), "\n") {
		var rec map[string]any
		if err := json.Unmarshal([]byte(line), &rec); err != nil {
			t.Fatalf("unmarshal log line %q: %v", line, err)
		}
		if rec["level"] == "WARN" {
			t.Fatalf("unexpected WARN line: %+v", rec)
		}
		if rec["msg"] != "vendor probe completed" {
			continue
		}
		infoCount++
		if _, has := rec["in_range"]; has {
			t.Fatalf("probe log still carries in_range: %+v", rec)
		}
		if rec["version"] != probeLogTestFutureVersion {
			t.Fatalf("probe log version = %v, want %s", rec["version"], probeLogTestFutureVersion)
		}
	}
	if infoCount != wantInfo {
		t.Fatalf("infoCount = %d, want %d", infoCount, wantInfo)
	}
}
