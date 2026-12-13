package uiactions

import (
	"testing"
	"time"
)

const (
	injectedScreen = "test.injected"
	notesScreen    = "notes.main"
	fNote          = "note"
	moduleTest     = "test"
)

// blockingRedactor reports a secret when the whole text is one of its words.
type blockingRedactor map[string]bool

func (b blockingRedactor) Redact(s string) string {
	if b[s] {
		return "[secret]"
	}
	return s
}

func TestUIAE02PrefillRechecksTheNamesOfARegisteredScreen(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	// A screen that reached the map without going through prepare, so its
	// secret-looking field passed no registration check.
	f.svc.registry.mu.Lock()
	f.svc.registry.screens[injectedScreen] = &Screen{
		ID: injectedScreen, Title: "Injected", Module: moduleTest,
		Fields: []Field{{Name: "password", Type: TypeText, MaxBytes: 40}},
	}
	f.svc.registry.mu.Unlock()
	_, err := f.svc.Prefill(t.Context(), sessA1, injectedScreen, Draft{"password": "x"})
	wantCode(t, err, CodeSecretField, "")
	if f.delivered() != 0 {
		t.Fatalf("%d requests reached the desktop, want none", f.delivered())
	}
	for _, name := range []string{"Password", "PASSWORD", "Key_Material", "api_token"} {
		f.clk.Advance(RateWindow)
		_, err = f.prefill(t, sessA1, Draft{name: "x"})
		wantCode(t, err, CodeSecretField, "")
	}
}

func TestUIAE17LockedVaultRefusesAPrefillWithFieldsOnAnyScreen(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	notes := Screen{ID: notesScreen, Title: "Notes", Module: "notes", Fields: []Field{{Name: fNote, Type: TypeText, MaxBytes: 40}}}
	if err := f.svc.Registry().RegisterModule("notes", []Screen{notes}); err != nil {
		t.Fatal(err)
	}
	f.vault.set(true)
	_, err := f.svc.Prefill(t.Context(), sessA1, notesScreen, Draft{fNote: "hello"})
	wantCode(t, err, CodeVaultLocked, "")
	// An open and an empty draft carry no value to check, so they go on.
	f.clk.Advance(RateWindow)
	if res, err := f.svc.Open(t.Context(), sessA1, notesScreen, ""); err != nil || res.Status != StatusDelivered {
		t.Fatalf("open on a screen that needs no vault = %+v, %v", res, err)
	}
	f.vault.set(false)
	f.clk.Advance(RateWindow)
	if res, err := f.svc.Prefill(t.Context(), sessA1, notesScreen, Draft{fNote: "hello"}); err != nil || res.Status != StatusDelivered {
		t.Fatalf("prefill with the vault unlocked = %+v, %v", res, err)
	}
}

func TestUIAE08NFCCannotChangeAHostOrHideASecret(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	for name, host := range map[string]string{
		"kelvin sign":        "hostK.example",
		"greek question":     "db;.example",
		"greek varia":        "db`.example",
		"plain non-ASCII":    "dé.example",
		"decomposed non-ASC": "dé.example",
	} {
		f.clk.Advance(RateWindow)
		_, err := f.prefill(t, sessA1, Draft{fHost: host})
		if err == nil {
			t.Errorf("%s: host %q was accepted", name, host)
			continue
		}
		wantCode(t, err, CodeInvalidValue, fHost)
	}
	if f.delivered() != 0 {
		t.Fatalf("%d requests reached the desktop, want none", f.delivered())
	}
	f.clk.Advance(RateWindow)
	if _, err := f.prefill(t, sessA1, Draft{fHost: "db.example.com"}); err != nil {
		t.Fatalf("an ASCII host = %v", err)
	}
	// The redactor sees the text as sent and its NFC form: a secret that only
	// matches before normalisation is still refused.
	f.svc.opts.Redactor = blockingRedactor{"K": true}
	f.clk.Advance(RateWindow)
	_, err := f.prefill(t, sessA1, Draft{fName: "K"})
	wantCode(t, err, CodeSecretField, fName)
	f.svc.opts.Redactor = blockingRedactor{"K": true}
	f.clk.Advance(RateWindow)
	_, err = f.prefill(t, sessA1, Draft{fName: "K"})
	wantCode(t, err, CodeSecretField, fName)
}

func TestUIAE17AFailedOpenForgetsThePreviousItem(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	if _, err := f.svc.Open(t.Context(), sessA1, screenForm, "item-a"); err != nil {
		t.Fatal(err)
	}
	f.clk.Advance(RateWindow)
	// item-b belongs to another workspace: the open fails.
	_, err := f.svc.Open(t.Context(), sessA1, screenForm, "item-b")
	wantCode(t, err, CodeItemNotVisible, "")
	// The draft is checked against no item, not against item-a.
	f.clk.Advance(RateWindow)
	_, err = f.prefill(t, sessA1, Draft{fMode: "B"})
	wantCode(t, err, CodeInvalidValue, fMode)
}

func TestUIAE17OpenedItemIsRemembered10MinutesIndependentlyOfTheMute(t *testing.T) {
	t.Parallel()
	if OpenedMemory != 10*time.Minute {
		t.Fatalf("OpenedMemory = %s, want 10m", OpenedMemory)
	}
	f := newFixture(t)
	if _, err := f.svc.Open(t.Context(), sessA1, screenForm, "item-a"); err != nil {
		t.Fatal(err)
	}
	// f.prefill moves the clock a minute before each call.
	f.clk.Advance(OpenedMemory - 2*RateWindow)
	if res, err := f.prefill(t, sessA1, Draft{fMode: "B"}); err != nil || res.Status != StatusDelivered {
		t.Fatalf("prefill just inside the memory = %+v, %v", res, err)
	}
	_, err := f.prefill(t, sessA1, Draft{fMode: "B"})
	wantCode(t, err, CodeInvalidValue, fMode)
}
