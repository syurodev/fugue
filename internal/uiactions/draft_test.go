package uiactions

import (
	"encoding/json"
	"errors"
	"strings"
	"testing"
)

func (f *fixture) prefill(t *testing.T, sessionID string, d Draft) (Result, error) {
	t.Helper()
	// Each call comes from a fresh minute so the rate limit never decides a
	// test about values.
	f.clk.Advance(RateWindow)
	return f.svc.Prefill(t.Context(), sessionID, screenForm, d)
}

func (f *fixture) delivered() int { return len(f.windows.payloads(wsA)) }

func TestUIAE03UnknownScreenFieldAndLookalikeIDsAreRefused(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	for _, id := range []string{"", "test.forms", "Test.Form", "test.form ", " test.form", "test.form\x00", "test/form", "test.fôrm"} {
		f.clk.Advance(RateWindow)
		_, err := f.svc.Open(t.Context(), sessA1, id, "")
		wantCode(t, err, CodeUnknownScreen, "")
		f.clk.Advance(RateWindow)
		_, err = f.svc.Prefill(t.Context(), sessA1, id, Draft{fName: "x"})
		wantCode(t, err, CodeUnknownScreen, "")
	}
	_, err := f.prefill(t, sessA1, Draft{fName: "ok", "hosts": "db"})
	wantCode(t, err, CodeUnknownField, "")
	_, err = f.prefill(t, sessA1, Draft{"NAME": "ok"})
	wantCode(t, err, CodeUnknownField, "")
	// One wrong field refuses the whole draft: the valid ones are not sent.
	_, err = f.prefill(t, sessA1, Draft{fName: "ok", fHost: "-bad", fPort: json.Number("22")})
	wantCode(t, err, CodeInvalidValue, fHost)
	if f.delivered() != 0 {
		t.Fatalf("%d requests reached the desktop, want none", f.delivered())
	}
	// A refusal never names an unknown field the agent made up.
	_, err = f.prefill(t, sessA1, Draft{"agent_chosen_name_" + knownKey: "x"})
	if err == nil || strings.Contains(err.Error(), knownKey) {
		t.Fatalf("error = %v, want a refusal that does not echo the name", err)
	}
}

func TestUIAE08ControlBidiAndNonASCIIValuesAreRefused(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	bad := map[string]Draft{
		"bidi override in a host":    {fHost: "db.example.com\u202e"},
		"control char in a host":     {fHost: "db\x00.example.com"},
		"newline in a name":          {fName: "a\nb"},
		"zero width space in a name": {fName: "a\u200bb"},
		"line separator":             {fName: "a\u2028b"},
		"isolate in a path":          {fKeyPath: "/home/u/\u2066id"},
		"tab in a path":              {fKeyPath: "/home/u/\tid"},
		"non ASCII host":             {fHost: "dé.internal"},
		"invalid UTF-8":              {fName: "a\xffb"},
		"a number for a text field":  {fName: json.Number("5")},
		"a bool for a text field":    {fName: true},
		"an object":                  {fName: map[string]any{"a": 1}},
		"a null":                     {fName: nil},
	}
	for name, draft := range bad {
		_, err := f.prefill(t, sessA1, draft)
		var refused *Error
		if !errors.As(err, &refused) || refused.Code != CodeInvalidValue {
			t.Errorf("%s: error = %v, want invalid_value", name, err)
		}
	}
	if f.delivered() != 0 {
		t.Fatalf("%d requests reached the desktop, want none", f.delivered())
	}
	// A precomposed letter is already NFC and passes; punycode is ASCII.
	if _, err := f.prefill(t, sessA1, Draft{fName: "café", fHost: "xn--d-cga.internal"}); err != nil {
		t.Fatalf("a precomposed name and a punycode host = %v", err)
	}
}

const vietnameseNFC = "Ti\u1ebfng Vi\u1ec7t"

func TestUIAE08NonASCIIScriptsAreAcceptedAndDeliveredAsNFC(t *testing.T) {
	t.Parallel()
	cases := map[string]struct{ in, want string }{
		"vietnamese decomposed": {"Tie\u0302\u0301ng Vie\u0323\u0302t", vietnameseNFC},
		"vietnamese composed":   {vietnameseNFC, vietnameseNFC},
		"thai":                  {"\u0e20\u0e32\u0e29\u0e32\u0e44\u0e17\u0e22", "\u0e20\u0e32\u0e29\u0e32\u0e44\u0e17\u0e22"},
		"hangul jamo":           {"\u1112\u1161\u11ab", "\ud55c"},
		"latin decomposed":      {"cafe\u0301", "caf\u00e9"},
	}
	for name, c := range cases {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			f := newFixture(t)
			if _, err := f.prefill(t, sessA1, Draft{fName: c.in, fKeyPath: "/h/" + c.in}); err != nil {
				t.Fatalf("prefill = %v, want accepted", err)
			}
			payloads := f.windows.payloads(wsA)
			if len(payloads) != 1 {
				t.Fatalf("%d requests delivered, want 1", len(payloads))
			}
			got := decodeRequest(t, payloads[0]).Draft
			if got[fName] != c.want || got[fKeyPath] != "/h/"+c.want {
				t.Errorf("draft = %q, want NFC %q", got, c.want)
			}
		})
	}
}

func TestUIAE17TypeRules(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	invalid := map[string]Draft{
		"port zero":         {fPort: json.Number("0")},
		"port too big":      {fPort: json.Number("65536")},
		"port negative":     {fPort: json.Number("-1")},
		"port with a plus":  {fPort: "+22"},
		"port with a space": {fPort: " 22"},
		"port exponent":     {fPort: json.Number("1e2")},
		"port fraction":     {fPort: json.Number("22.5")},
		"port text":         {fPort: "twenty"},
		"port a bool":       {fPort: true},
		"port ten digits":   {fPort: json.Number("0000000022")},
		"enum other case":   {fMode: "a"},
		"enum unknown":      {fMode: "C"},
		"enum padded":       {fMode: "A "},
		"bool yes":          {fFlag: "yes"},
		"bool a number":     {fFlag: json.Number("1")},
		"ref not found":     {fJump: "nobody"},
		"ref of other case": {fJump: "Bastion"},
		"empty path":        {fKeyPath: ""},
	}
	for name, draft := range invalid {
		_, err := f.prefill(t, sessA1, draft)
		var refused *Error
		if !errors.As(err, &refused) || refused.Code != CodeInvalidValue {
			t.Errorf("%s: error = %v, want invalid_value", name, err)
		}
	}
	for name, draft := range map[string]Draft{
		"port as a number": {fPort: json.Number("443")},
		"port as text":     {fPort: "443"},
		"enum":             {fMode: "B", fHost: "db"},
		"bool as a bool":   {fFlag: true},
		"bool as text":     {fFlag: "false"},
		"ref":              {fJump: bastionHost},
		"an empty draft":   {},
	} {
		if _, err := f.prefill(t, sessA1, draft); err != nil {
			t.Errorf("%s: %v", name, err)
		}
	}
	_, err := f.prefill(t, sessA1, Draft{fName: strings.Repeat("x", 41)})
	wantCode(t, err, CodeTooLarge, fName)
	// A resolver that fails for another reason is not an invalid value: the
	// agent must not learn it from a refusal code.
	_, err = f.prefill(t, sessA1, Draft{fJump: "boom"})
	var refused *Error
	if err == nil || errors.As(err, &refused) {
		t.Fatalf("a resolver failure = %v, want a plain error", err)
	}
	// The ref resolves in the session's workspace only.
	if _, err := f.prefill(t, sessB1, Draft{fJump: bastionHost}); err == nil {
		t.Fatal("a ref resolved in another workspace")
	}
}

func TestUIAE17DraftSizeLimits(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	big := Draft{}
	for i := range MaxDraftFields + 1 {
		big["f"+string(rune('a'+i%26))+string(rune('a'+i/26))] = "x"
	}
	_, err := f.prefill(t, sessA1, big)
	wantCode(t, err, CodeTooLarge, "")
	over := Draft{fName: strings.Repeat("x", 4000), fHost: strings.Repeat("y", 4000), fKeyPath: strings.Repeat("z", 400)}
	_, err = f.prefill(t, sessA1, over)
	wantCode(t, err, CodeTooLarge, "")
}

func TestUIAE17DraftValidatorUsesTheSavedItem(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	// A new form has no saved host: mode B alone does not fit.
	_, err := f.prefill(t, sessA1, Draft{fMode: "B"})
	wantCode(t, err, CodeInvalidValue, fMode)
	// The host reads the item this session opened and validates against it.
	f.clk.Advance(RateWindow)
	if _, err = f.svc.Open(t.Context(), sessA1, screenForm, "item-a"); err != nil {
		t.Fatal(err)
	}
	res, err := f.prefill(t, sessA1, Draft{fMode: "B"})
	if err != nil || res.Status != StatusDelivered {
		t.Fatalf("prefill on the opened item = %+v, %v", res, err)
	}
	req := decodeRequest(t, f.windows.payloads(wsA)[1])
	if req.ItemID != "item-a" || req.Kind != KindPrefill {
		t.Fatalf("prefill request = %+v, want it on item-a", req)
	}
	// Opening the screen without an item forgets the item.
	f.clk.Advance(RateWindow)
	if _, err = f.svc.Open(t.Context(), sessA1, screenForm, ""); err != nil {
		t.Fatal(err)
	}
	_, err = f.prefill(t, sessA1, Draft{fMode: "B"})
	wantCode(t, err, CodeInvalidValue, fMode)
	// Another session's opened item is not this session's.
	f.clk.Advance(RateWindow)
	if _, err = f.svc.Open(t.Context(), sessA2, screenForm, "item-a"); err != nil {
		t.Fatal(err)
	}
	_, err = f.prefill(t, sessA1, Draft{fMode: "B"})
	wantCode(t, err, CodeInvalidValue, fMode)
}

func TestUIAE17VaultLockedAnswersWithoutAnyPrompt(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	f.vault.set(true)
	_, err := f.svc.Open(t.Context(), sessA1, screenForm, "")
	wantCode(t, err, CodeVaultLocked, "")
	_, err = f.prefill(t, sessA1, Draft{fName: "x"})
	wantCode(t, err, CodeVaultLocked, "")
	if f.delivered() != 0 {
		t.Fatal("a request reached the desktop while the vault was locked")
	}
	// A screen that needs no vault opens.
	f.clk.Advance(RateWindow)
	if res, err := f.svc.Open(t.Context(), sessA1, "test.list", ""); err != nil || res.Status != StatusDelivered {
		t.Fatalf("open of a screen without the vault = %+v, %v", res, err)
	}
	f.vault.set(false)
	if _, err := f.prefill(t, sessA1, Draft{fName: "x"}); err != nil {
		t.Fatal(err)
	}
}

func TestUIAE17ItemIDRules(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	open := func(screen, id string) error {
		f.clk.Advance(RateWindow)
		_, err := f.svc.Open(t.Context(), sessA1, screen, id)
		return err
	}
	wantCode(t, open("test.list", "item-a"), CodeInvalidValue, "")
	wantCode(t, open(screenForm, strings.Repeat("i", MaxItemIDBytes+1)), CodeTooLarge, "")
	wantCode(t, open(screenForm, "item\x00a"), CodeInvalidValue, "")
	wantCode(t, open(screenForm, "item\u202ea"), CodeInvalidValue, "")
	wantCode(t, open(screenForm, "missing"), CodeItemNotVisible, "")
	if err := open(screenForm, "item-a"); err != nil {
		t.Fatal(err)
	}
}
