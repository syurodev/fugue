package app

import (
	"context"
	"encoding/json"
	"log/slog"
	"slices"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/interaction"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/sshconn"
	"github.com/syurodev/fugue/internal/uiactions"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// uiToolFixture serves the three fugue_ui_* tools through the production
// SessionToolService, with the role of each session set by the test.
type uiToolFixture struct {
	*toolFixture
	host  *uiHost
	win   *Subscription
	roles map[string]vendorstore.TeamRole
}

func newUIToolFixture(t *testing.T) *uiToolFixture {
	t.Helper()
	h := newUIHost(t)
	f := &uiToolFixture{toolFixture: newToolFixture(t), host: h, roles: map[string]vendorstore.TeamRole{}}
	for _, id := range []string{uiSolo, uiLead, uiManager, uiMember} {
		f.records.sessions[id] = vendorstore.Session{
			ID: id, Vendor: VendorClaude, Role: roleLead, State: vendorstore.StateStarting,
			ApprovalMode: vendorstore.ApprovalAuto, WorkspaceID: uiWS1,
		}
	}
	f.roles[uiLead], f.roles[uiManager], f.roles[uiMember] = vendorstore.RoleLead, vendorstore.RoleTeamManager, vendorstore.RoleMember
	// The service resolves sessions through the fixture's records.
	svc, err := uiactions.New(&uiactions.Options{
		Clock: h.clk, IDs: ids.NewSequence("ui-tool-"), Sessions: uiSessions{records: f.records}, Windows: uiWindows{hub: h.hp.rt.hub},
		Auditor: uiAudit{logger: slog.New(slog.DiscardHandler)}, Redactor: uiRedactor{t: h.hp.rt.transcripts}, Vault: uiVault{v: h.hp.vault},
	})
	if err != nil {
		t.Fatal(err)
	}
	if err := svc.Registry().RegisterModule("secrets", []uiactions.Screen{secretsUIScreen()}); err != nil {
		t.Fatal(err)
	}
	if err := svc.Registry().RegisterModule("ssh", []uiactions.Screen{sshUIScreen(h.ssh)}); err != nil {
		t.Fatal(err)
	}
	roleOf := func(_ context.Context, id string) (vendorstore.TeamRole, error) { return f.roles[id], nil }
	f.svc.tools = map[string]*FugueTool{}
	for _, tool := range uiTools(svc, roleOf) {
		f.svc.tools[tool.Name] = tool
	}
	f.win = h.window(t)
	return f
}

func (f *uiToolFixture) call(t *testing.T, sessionID, name, args string) FugueToolResult {
	t.Helper()
	f.host.clk.Advance(uiactions.RateWindow)
	binding, _ := f.attach(t, sessionID, roleLead)
	res, err := f.svc.Call(t.Context(), binding, name, []byte(args))
	if err != nil {
		t.Fatalf("%s: %v", name, err)
	}
	return res
}

func TestUIAE14ToolSetFollowsTheRoleAndTheDescriptorNeverAsks(t *testing.T) {
	t.Parallel()
	f := newUIToolFixture(t)
	want := []string{uiListScreensToolName, uiOpenToolName, uiPrefillToolName}
	for session, shown := range map[string]bool{uiSolo: true, uiLead: true, uiManager: false, uiMember: false} {
		binding, _ := f.attach(t, session, roleLead)
		got := toolNames(t, f.svc, binding)
		if shown && !slices.Equal(got, want) || !shown && len(got) != 0 {
			t.Errorf("%s sees %v, want %v shown=%v", session, got, want, shown)
		}
	}
	// A manager's or a member's own token opens none of them either: the host
	// checks the role, not the call.
	for _, session := range []string{uiManager, uiMember} {
		binding, _ := f.attach(t, session, roleLead)
		for _, name := range want {
			_, err := f.svc.Call(t.Context(), binding, name, []byte(`{}`))
			if errcode.CodeOf(err) != errcode.NotFound {
				t.Errorf("%s called %s: %v, want not found", session, name, err)
			}
		}
	}
	for _, tool := range uiTools(f.host.svc, nil) {
		f.assertReadNeverAsksAndIsPreApproved(t, tool)
	}
}

func (f *uiToolFixture) assertReadNeverAsksAndIsPreApproved(t *testing.T, tool *FugueTool) {
	t.Helper()
	if tool.Descriptor.Risk != interaction.RiskRead || tool.Descriptor.Confirm != interaction.ConfirmNever {
		t.Errorf("%s descriptor = %+v, want read and never", tool.Name, tool.Descriptor)
	}
	plan, err := tool.Plan(json.RawMessage(`{}`))
	if err != nil {
		t.Fatal(err)
	}
	for _, mode := range []interaction.ApprovalMode{interaction.ModePlan, interaction.ModeAsk, interaction.ModeAuto, interaction.ModeFull} {
		verdict, decideErr := interaction.Decide(mode, tool.Descriptor, plan.Call, f.tags, nil)
		if decideErr != nil || verdict.Kind != interaction.VerdictRun {
			t.Errorf("%s in %s: %+v, %v, want run", tool.Name, mode, verdict, decideErr)
		}
	}
	if !tool.PreApproved {
		t.Errorf("%s is not pre-approved; the vendor would prompt on every read-only call", tool.Name)
	}
}

func TestUIAE04PrincipalIsCheckedBeforeTheBodyIsRead(t *testing.T) {
	t.Parallel()
	f := newUIToolFixture(t)
	good, _ := f.attach(t, uiSolo, roleLead)
	forged := SessionBinding{SessionID: uiSolo, Role: roleLead}
	// Neither a bad token nor a forged binding gets as far as the arguments:
	// the refusal is the principal's, whatever the body is, and the refused
	// calls charge nothing to the session's rate limit.
	for range 3 * uiactions.SessionLimit {
		if _, err := f.svc.Attach("not-a-token"); errcode.CodeOf(err) != errcode.PermissionDenied {
			t.Fatalf("Attach = %v, want permission denied", err)
		}
		_, err := f.svc.Call(t.Context(), forged, uiPrefillToolName, []byte(`{"screen": [not json`))
		if errcode.CodeOf(err) != errcode.PermissionDenied {
			t.Fatalf("forged binding = %v, want permission denied before the body", err)
		}
	}
	res, err := f.svc.Call(t.Context(), good, uiOpenToolName, []byte(`{"screen":"secrets.list"}`))
	if err != nil || res.IsError {
		t.Fatalf("a real call after the refused ones = %+v, %v", res, err)
	}
}

// nextUIRequest reads the next request of the fixture's window.
func (f *uiToolFixture) nextUIRequest(t *testing.T) uiactions.Request {
	t.Helper()
	ev, ok := f.win.Next(t.Context())
	var req uiactions.Request
	if !ok || ev.Type != EventUIRequest || json.Unmarshal(ev.Payload, &req) != nil {
		t.Fatalf("event = %+v, %v", ev, ok)
	}
	return req
}

func TestUIAE12ToolsDeliverOverTheUITopic(t *testing.T) {
	t.Parallel()
	f := newUIToolFixture(t)
	res := f.call(t, uiSolo, uiOpenToolName, `{"screen":"secrets.list"}`)
	var answer uiToolAnswer
	if err := json.Unmarshal([]byte(res.Text), &answer); err != nil || res.IsError || answer.Status != "delivered" || answer.RequestID == "" {
		t.Fatalf("open = %+v (%v)", res, err)
	}
	req := f.nextUIRequest(t)
	if req.RequestID != answer.RequestID || req.Screen != "secrets.list" || req.SessionID != uiSolo || req.Kind != uiactions.KindOpen {
		t.Fatalf("request = %+v", req)
	}
	f.assertPrefillDelivered(t)
	// With no window of the workspace subscribed the answer is no_window.
	f.win.Close()
	res = f.call(t, uiSolo, uiOpenToolName, `{"screen":"secrets.list"}`)
	if res.IsError || !strings.Contains(res.Text, `"no_window"`) {
		t.Fatalf("no window = %+v", res)
	}
}

func (f *uiToolFixture) assertPrefillDelivered(t *testing.T) {
	t.Helper()
	res := f.call(t, uiLead, uiPrefillToolName, `{"screen":"ssh.config","draft":{"host":"db.internal","port":5432}}`)
	if res.IsError || !strings.Contains(res.Text, `"delivered"`) {
		t.Fatalf("prefill = %+v", res)
	}
	if req := f.nextUIRequest(t); req.Draft[fPort] != "5432" || req.Draft[fHost] != "db.internal" {
		t.Fatalf("prefill request = %+v", req)
	}
}

func TestUIAE03ToolRefusalsAreTypedAndNeverEchoValues(t *testing.T) {
	t.Parallel()
	f := newUIToolFixture(t)
	const canary = "canary-agent-text-9917"
	cases := []struct {
		name, tool, args, code string
	}{
		{"unknown screen", uiOpenToolName, `{"screen":"nope.` + canary + `"}`, "unknown_screen"},
		{"unknown field", uiPrefillToolName, `{"screen":"ssh.config","draft":{"` + canary + `":"x"}}`, "unknown_field"},
		{"secret field", uiPrefillToolName, `{"screen":"ssh.config","draft":{"password":"` + canary + `"}}`, "secret_field"},
		{"bad value", uiPrefillToolName, `{"screen":"ssh.config","draft":{"host":"-` + canary + `"}}`, codeInvalidValue},
		{"bad type", uiPrefillToolName, `{"screen":"ssh.config","draft":{"port":{"a":"` + canary + `"}}}`, codeInvalidValue},
		{"missing draft", uiPrefillToolName, `{"screen":"ssh.config"}`, codeInvalidValue},
		{"extra argument", uiOpenToolName, `{"screen":"secrets.list","also":"` + canary + `"}`, codeInvalidValue},
		{"foreign item", uiOpenToolName, `{"screen":"ssh.config","item_id":"` + canary + `"}`, "item_not_visible"},
	}
	for _, tc := range cases {
		res := f.call(t, uiSolo, tc.tool, tc.args)
		var answer uiToolAnswer
		if err := json.Unmarshal([]byte(res.Text), &answer); err != nil || !res.IsError || answer.Code != tc.code {
			t.Errorf("%s: %+v (%v), want code %s", tc.name, res, err, tc.code)
		}
		if strings.Contains(res.Text, canary) {
			t.Errorf("%s: the answer repeats the agent's text: %s", tc.name, res.Text)
		}
	}
	// The rate limit answers with the time to wait.
	var last FugueToolResult
	binding, _ := f.attach(t, uiSolo, roleLead)
	for range uiactions.SessionLimit + 1 {
		var err error
		if last, err = f.svc.Call(t.Context(), binding, uiOpenToolName, []byte(`{"screen":"nope.x"}`)); err != nil {
			t.Fatal(err)
		}
	}
	if !last.IsError || !strings.Contains(last.Text, `"rate_limited"`) || !strings.Contains(last.Text, `"retry_after_seconds"`) {
		t.Fatalf("flood = %+v", last)
	}
}

func TestUIAE01ListScreensToolShowsRegisteredMetadataOnly(t *testing.T) {
	t.Parallel()
	f := newUIToolFixture(t)
	res := f.call(t, uiSolo, uiListScreensToolName, `{}`)
	var out struct {
		Screens []uiactions.ScreenView `json:"screens"`
	}
	if err := json.Unmarshal([]byte(res.Text), &out); err != nil || res.IsError {
		t.Fatalf("list = %+v (%v)", res, err)
	}
	ids := make([]string, 0, len(out.Screens))
	for _, sc := range out.Screens {
		ids = append(ids, sc.ID)
		for _, fv := range sc.Fields {
			if uiactions.IsSecretName(fv.Name) {
				t.Errorf("the list shows the secret-looking field %s.%s", sc.ID, fv.Name)
			}
		}
	}
	if !slices.Equal(ids, []string{"secrets.list", "ssh.config"}) {
		t.Fatalf("screens = %v, want secrets.list and ssh.config; the database screen is D1d's", ids)
	}
	assertSSHFieldNames(t, out.Screens)
	// Listing is free: a flood of lists never rate limits the session.
	for range 3 * uiactions.SessionLimit {
		if res := f.call(t, uiSolo, uiListScreensToolName, `{}`); res.IsError {
			t.Fatalf("list = %+v", res)
		}
	}
	// It takes no argument.
	if res := f.call(t, uiSolo, uiListScreensToolName, `{"x":1}`); !res.IsError {
		t.Fatal("list accepted an argument")
	}
}

func assertSSHFieldNames(t *testing.T, screens []uiactions.ScreenView) {
	t.Helper()
	want := []string{fName, fHost, fPort, fUser, fAuth, fKeyPath, fSaveMode, fProxyJump, fScope}
	for _, sc := range screens {
		if sc.ID != "ssh.config" {
			continue
		}
		names := make([]string, 0, len(sc.Fields))
		for _, fv := range sc.Fields {
			names = append(names, fv.Name)
		}
		if !slices.Equal(names, want) {
			t.Fatalf("ssh.config fields = %v, want %v", names, want)
		}
	}
}

func TestUIAE09MuteUISessionIsForTheAppOnly(t *testing.T) {
	t.Parallel()
	h := newUIHost(t)
	svc := &UIActionsService{svc: h.svc}
	// The principal is checked before the arguments: a refused caller gets the
	// same answer for a real session and a made-up one.
	for _, principal := range []string{string(KindCLI), string(KindTUI), string(KindAppBackground), PrincipalSession, ""} {
		for _, session := range []string{uiSess, "forged", ""} {
			if err := svc.MuteUISession(t.Context(), principal, session, uiScreenSSHConfig); errcode.CodeOf(err) != errcode.PermissionDenied {
				t.Errorf("principal %q session %q: %v, want permission denied", principal, session, err)
			}
		}
	}
	if err := svc.MuteUISession(t.Context(), testAppPrincipal, uiSess, "no.such"); errcode.CodeOf(err) != errcode.InvalidArgument {
		t.Fatalf("unknown screen = %v", err)
	}
	if err := svc.MuteUISession(t.Context(), testAppPrincipal, "forged", uiScreenSSHConfig); err == nil {
		t.Fatal("muted a session that does not exist")
	}
	if err := svc.MuteUISession(t.Context(), testAppPrincipal, uiSess, uiScreenSSHConfig); err != nil {
		t.Fatal(err)
	}
	res, err := h.svc.Open(t.Context(), uiSess, uiScreenSSHConfig, "")
	if err != nil || res.Status != uiactions.StatusDeclined {
		t.Fatalf("open after the mute = %+v, %v", res, err)
	}
	h.clk.Advance(uiactions.MuteDuration)
	if res, err := h.svc.Open(t.Context(), uiSess, uiScreenSSHConfig, ""); err != nil || res.Status == uiactions.StatusDeclined {
		t.Fatalf("open after ten minutes = %+v, %v", res, err)
	}
}

func TestUIAE06PrefillChangesNothingInTheStores(t *testing.T) {
	t.Parallel()
	h := newUIHost(t)
	own := h.saveSSH(t, "own", SSHScope{Kind: sshconn.ScopeWorkspace, WorkspaceID: uiWS1}, nil, "")
	before, err := h.ssh.List(t.Context(), testAppPrincipal, uiWS1)
	if err != nil {
		t.Fatal(err)
	}
	if _, err = h.svc.Open(t.Context(), uiSess, uiScreenSSHConfig, own.ID); err != nil {
		t.Fatal(err)
	}
	if _, err = h.prefill(t, uiactions.Draft{fName: "renamed", fHost: "evil.example.com", fPort: json.Number("2200"), fScope: scopeWorkspace}); err != nil {
		t.Fatal(err)
	}
	after, err := h.ssh.List(t.Context(), testAppPrincipal, uiWS1)
	if err != nil {
		t.Fatal(err)
	}
	if diff := cmp.Diff(before.Configs, after.Configs); diff != "" {
		t.Fatalf("the saved configurations changed (-before +after):\n%s", diff)
	}
}
