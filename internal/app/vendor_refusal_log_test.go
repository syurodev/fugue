package app

import (
	"encoding/json"
	"log/slog"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/testutil"
)

// refusalLogCanary doubles as the leak probe: a prompt text and a profile
// value that must never appear in the refusal log.
const refusalLogCanary = "refusal-log-secret-prompt"

// TestVendorRefusalLogsCarryErrorCodeWithoutPrompt pins FUG-192
// (vendor-runtime §17): every refused Start, Resume, Send and Steer leaves one
// WARN line whose metadata carries operation, workspace_id, the session when
// present and error_code, and the log never carries prompt text or profile
// values.
func TestVendorRefusalLogsCarryErrorCodeWithoutPrompt(t *testing.T) {
	t.Parallel()
	f := newVendorServiceFixture(t)
	var buf testutil.SyncBuffer
	f.svc.logger = slog.New(redact.NewJSONHandler(&buf, slog.LevelDebug))

	_, startErr := f.svc.Start(t.Context(), testAppPrincipal, &StartVendorSession{
		CommandID: "ref-start", Vendor: VendorClaude, WorkspaceID: f.ws, RootName: "no-such-root",
	})
	requireCode(t, startErr, errcode.WorkspaceRootInvalid)
	_, resumeErr := f.svc.Resume(t.Context(), testAppPrincipal, &ResumeVendorSession{
		CommandID: "ref-resume", SessionID: testNoSession, Profile: VendorProfile{ResumeSessionID: refusalLogCanary},
	})
	requireCode(t, resumeErr, errcode.VendorInvalidProfile)
	requireCode(t, f.svc.Send(t.Context(), testAppPrincipal, VendorInput{
		CommandID: "ref-send", SessionID: testNoSession, Text: refusalLogCanary,
	}), errcode.VendorSessionNotFound)
	requireCode(t, f.svc.Steer(t.Context(), testAppPrincipal, VendorInput{
		CommandID: "ref-steer", SessionID: testNoSession, Text: refusalLogCanary,
	}), errcode.VendorSessionNotFound)

	records := assertRefusalRecords(t, buf.String())
	want := []map[string]any{
		{logFieldOperation: vendorOpStart, logFieldVendor: VendorClaude, logFieldWorkspaceID: f.ws, logFieldErrorCode: string(errcode.WorkspaceRootInvalid)},
		{logFieldOperation: vendorOpResume, logFieldSessionID: testNoSession, logFieldErrorCode: string(errcode.VendorInvalidProfile)},
		{logFieldOperation: vendorOpSend, logFieldSessionID: testNoSession, logFieldErrorCode: string(errcode.VendorSessionNotFound)},
		{logFieldOperation: vendorOpSteer, logFieldSessionID: testNoSession, logFieldErrorCode: string(errcode.VendorSessionNotFound)},
	}
	if len(records) != len(want) {
		t.Fatalf("refusal records = %d, want %d", len(records), len(want))
	}
	for i, rec := range records {
		for key, value := range want[i] {
			if rec[key] != value {
				t.Fatalf("refusal %d %s = %v, want %v", i, key, rec[key], value)
			}
		}
	}
	// A start refusal has no session yet; a resume refusal names no vendor.
	if _, has := records[0][logFieldSessionID]; has {
		t.Fatalf("the start refusal carries a session_id: %+v", records[0])
	}
	if _, has := records[1][logFieldVendor]; has {
		t.Fatalf("the resume refusal carries a vendor: %+v", records[1])
	}
}

// assertRefusalRecords parses the log into the vendor rpc refused records and
// fails when any other line, a non-WARN level or an empty error_code shows up,
// or when the canary text leaked into the output.
func assertRefusalRecords(t *testing.T, rawLogs string) []map[string]any {
	t.Helper()
	if strings.Contains(rawLogs, refusalLogCanary) {
		t.Fatalf("the refusal log carries the prompt canary: %q", rawLogs)
	}
	var records []map[string]any
	for _, line := range strings.Split(strings.TrimSpace(rawLogs), "\n") {
		if line == "" {
			continue
		}
		var rec map[string]any
		if err := json.Unmarshal([]byte(line), &rec); err != nil {
			t.Fatalf("unmarshal log line %q: %v", line, err)
		}
		if rec["msg"] != "vendor rpc refused" {
			t.Fatalf("unexpected log line %q", rec["msg"])
		}
		if rec["level"] != "WARN" {
			t.Fatalf("refusal level = %v, want WARN", rec["level"])
		}
		if code, has := rec[logFieldErrorCode].(string); !has || code == "" {
			t.Fatalf("refusal without an error_code: %+v", rec)
		}
		records = append(records, rec)
	}
	if len(records) == 0 {
		t.Fatal("no refusal record was logged")
	}
	return records
}
