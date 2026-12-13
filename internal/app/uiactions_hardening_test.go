package app

import (
	"encoding/json"
	"errors"
	"testing"

	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/uiactions"
	"github.com/syurodev/fugue/internal/vendorstore"
)

func TestUIAE17RedactorWithoutTranscriptsFailsClosed(t *testing.T) {
	t.Parallel()
	none := uiRedactor{}
	if got := none.Redact("anything"); got == "anything" {
		t.Fatal("a missing redactor let a value through")
	}
	if got := none.Redact(""); got != "" {
		t.Fatalf("an empty text = %q, want it unchanged", got)
	}
	h := newUIHost(t)
	records := &fakeSessionRecords{sessions: map[string]vendorstore.Session{
		uiSess: {ID: uiSess, Vendor: VendorClaude, State: vendorstore.StateStarting, WorkspaceID: uiWS1},
	}}
	// The service as wireTeamServices builds it, with no transcripts yet.
	svc, err := h.hp.newUIActionsService(&uiActionsDeps{
		records: records, hub: h.hp.rt.hub, vault: h.hp.vault, clock: h.clk, ids: ids.NewSequence("ui-nil-"),
	})
	if err != nil {
		t.Fatal(err)
	}
	_, err = svc.svc.Prefill(t.Context(), uiSess, uiScreenSSHConfig, uiactions.Draft{fName: "harmless"})
	var refused *uiactions.Error
	if !errors.As(err, &refused) || refused.Code != uiactions.CodeSecretField {
		t.Fatalf("prefill with no redactor = %v, want secret_field", err)
	}
}

func TestUIAE11InvalidJSONCallsCountTowardTheRateLimit(t *testing.T) {
	t.Parallel()
	f := newUIToolFixture(t)
	binding, _ := f.attach(t, uiSolo, roleLead)
	for i := range uiactions.SessionLimit {
		if _, err := f.svc.Call(t.Context(), binding, uiOpenToolName, []byte(`{"screen":`)); err == nil {
			t.Fatalf("call %d with invalid JSON was accepted", i)
		}
	}
	res, err := f.svc.Call(t.Context(), binding, uiOpenToolName, []byte(`{"screen":"secrets.list"}`))
	if err != nil {
		t.Fatal(err)
	}
	var answer uiToolAnswer
	if json.Unmarshal([]byte(res.Text), &answer) != nil || answer.Code != string(uiactions.CodeRateLimited) {
		t.Fatalf("a valid call after ten invalid ones = %+v, want rate_limited", res)
	}
}
