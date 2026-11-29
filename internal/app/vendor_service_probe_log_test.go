package app

import (
	"bytes"
	"context"
	"encoding/json"
	"log/slog"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/vendor"
)

const (
	probeLogTestOldVersion = "1.0.0"
	probeLogTestNewVersion = "1.0.1"
	probeLogTestRange      = "2.1.319..2.1.319"
)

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

func TestVendorProbeLogsInfoAndSingleWarnOutsideRange(t *testing.T) {
	t.Parallel()
	var buf bytes.Buffer
	logger := slog.New(redact.NewJSONHandler(&buf, slog.LevelDebug))
	ad := &stubProbeAdapter{
		probes: []vendor.Probe{
			makeUntestedProbe(probeLogTestOldVersion),
			makeUntestedProbe(probeLogTestOldVersion),
			makeUntestedProbe(probeLogTestNewVersion),
		},
	}
	svc := &VendorService{
		adapters: map[string]vendor.Adapter{VendorClaude: ad},
		logger:   logger,
	}

	for range 3 {
		if _, err := svc.Probe(t.Context(), string(KindApp), []string{VendorClaude}); err != nil {
			t.Fatalf("Probe: %v", err)
		}
	}

	assertProbeLogCounts(t, buf.String(), 3, 2)
}

func makeUntestedProbe(version string) vendor.Probe {
	return vendor.Probe{
		Version:        version,
		VersionTested:  false,
		VersionWarning: "claude " + version + " is outside the tested range " + probeLogTestRange + "; it runs unverified",
		TestedRange:    probeLogTestRange,
		Login:          vendor.LoginActive,
		Capability:     vendor.Capability{Steer: true},
	}
}

func assertProbeLogCounts(t *testing.T, rawLogs string, wantInfo, wantWarn int) {
	t.Helper()
	var infoCount, warnCount int
	for _, line := range strings.Split(strings.TrimSpace(rawLogs), "\n") {
		var rec map[string]any
		if err := json.Unmarshal([]byte(line), &rec); err != nil {
			t.Fatalf("unmarshal log line %q: %v", line, err)
		}
		if rec["level"] == "INFO" && rec["msg"] == "vendor probe completed" {
			infoCount++
		}
		if rec["level"] == "WARN" && rec["msg"] == "vendor CLI version is outside the tested range" {
			warnCount++
			if rec["vendor"] != VendorClaude || rec["range"] != probeLogTestRange {
				t.Fatalf("unexpected warn fields: %+v", rec)
			}
		}
	}
	if infoCount != wantInfo {
		t.Fatalf("infoCount = %d, want %d", infoCount, wantInfo)
	}
	if warnCount != wantWarn {
		t.Fatalf("warnCount = %d, want %d (once per untested version)", warnCount, wantWarn)
	}
}
