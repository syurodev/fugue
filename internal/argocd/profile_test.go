package argocd

import (
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
)

func TestArgoProfileRoundTripSurvivesRestart(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := f.local("Company Nonprod")
	p.Group, p.DefaultProjects = "payments", []string{"web", "api", "web"}
	saved := f.save(&p, testPassword)
	if saved.ID == "" || !saved.HasSecret || saved.AgentAccess != AgentRead {
		t.Fatalf("saved = %+v, want an id, has_secret and the default read access", saved)
	}
	again := f.build()
	got, err := again.Get(t.Context(), saved.ID, "")
	if err != nil {
		t.Fatal(err)
	}
	if got.Name != p.Name || got.BaseURL != f.argo.URL || got.Group != "payments" || len(got.DefaultProjects) != 2 || !got.HasSecret {
		t.Fatalf("got = %+v", got)
	}
}

func TestArgoSaveRefusesInvalidValues(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	cases := map[string]func(*Profile){
		"http to a remote host":  func(p *Profile) { p.BaseURL = "http://argocd.example.com" },
		"userinfo in base_url":   func(p *Profile) { p.BaseURL = "https://user:pw@argocd.example.com" },
		"path in base_url":       func(p *Profile) { p.BaseURL = "https://argocd.example.com/argo" },
		"query in base_url":      func(p *Profile) { p.BaseURL = "https://argocd.example.com/?x=1" },
		"ftp":                    func(p *Profile) { p.BaseURL = "ftp://argocd.example.com" },
		"empty env_label":        func(p *Profile) { p.EnvLabel = "" },
		"unprintable name":       func(p *Profile) { p.Name = "a\x00b" },
		"long name":              func(p *Profile) { p.Name = strings.Repeat("n", MaxNameRunes+1) },
		"local without username": func(p *Profile) { p.Username = "" },
		"missing save mode":      func(p *Profile) { p.SaveMode = "" },
		"unknown auth mode":      func(p *Profile) { p.AuthMode = "magic" },
		"unknown agent access":   func(p *Profile) { p.AgentAccess = "admin" },
		"workspace without id":   func(p *Profile) { p.Scope = Scope{Kind: ScopeWorkspace} },
	}
	for name, mutate := range cases {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			p := f.local("p-" + strings.ReplaceAll(name, " ", "-"))
			mutate(&p)
			_, err := f.svc.Save(t.Context(), &SaveInput{Profile: p})
			wantCode(t, err, errcode.ArgoCDInvalidProfile)
		})
	}
}

func TestArgoSaveAcceptsLiteralLoopbackHTTP(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	for i, base := range []string{"http://127.0.0.1:8080", "http://localhost", "http://[::1]:9", "HTTPS://Argo.Example.COM/"} {
		p := f.local("p" + string(rune('a'+i)))
		p.BaseURL = base
		if _, err := f.svc.Save(t.Context(), &SaveInput{Profile: p}); err != nil {
			t.Errorf("Save(%q): %v", base, err)
		}
	}
	got, err := f.svc.List(t.Context(), "")
	if err != nil {
		t.Fatal(err)
	}
	for _, p := range got.Profiles {
		if p.Name == "pd" && p.BaseURL != "https://argo.example.com" {
			t.Errorf("base_url = %q, want the canonical origin", p.BaseURL)
		}
	}
}

func TestArgoSSOBrowserIsReservedAndRefused(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := f.local("sso")
	p.AuthMode = AuthSSOBrowser
	_, err := f.svc.Save(t.Context(), &SaveInput{Profile: p})
	wantCode(t, err, errcode.ArgoCDModeUnsupported)
}

// TestArgoAgentWriteIsRefusedForProdAndUnknownLabels is the Done-when item that
// agent_access write needs dev, uat or stg.
func TestArgoAgentWriteIsRefusedForProdAndUnknownLabels(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	for _, label := range []string{"prod", "PROD", "qa", "sandbox"} {
		p := f.local("w-" + label)
		p.EnvLabel, p.AgentAccess = label, AgentWrite
		_, err := f.svc.Save(t.Context(), &SaveInput{Profile: p})
		wantCode(t, err, errcode.ArgoCDInvalidProfile)
	}
	for _, label := range []string{"dev", "uat", "stg"} {
		p := f.local("w-" + label)
		p.EnvLabel, p.AgentAccess = label, AgentWrite
		if _, err := f.svc.Save(t.Context(), &SaveInput{Profile: p}); err != nil {
			t.Errorf("label %q: %v", label, err)
		}
	}
	// A label change on an existing write profile is checked too.
	p := f.local("flip")
	p.AgentAccess = AgentWrite
	saved := f.save(&p, "")
	saved.EnvLabel = "prod"
	_, err := f.svc.Save(t.Context(), &SaveInput{Profile: saved})
	wantCode(t, err, errcode.ArgoCDInvalidProfile)
	// prod with read or none stays valid.
	p = f.local("prod-read")
	p.EnvLabel = "prod"
	f.save(&p, "")
}

func TestArgoNameIsUniquePerScopeAndScopesAreIsolated(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := f.local("dup")
	f.save(&p, "")
	_, err := f.svc.Save(t.Context(), &SaveInput{Profile: p})
	wantCode(t, err, errcode.ArgoCDNameTaken)
	ws := f.local("dup")
	ws.Scope = Scope{Kind: ScopeWorkspace, WorkspaceID: "ws-1"}
	saved := f.save(&ws, "")
	if _, err := f.svc.Get(t.Context(), saved.ID, "ws-2"); errcode.CodeOf(err) != errcode.ArgoCDNotFound {
		t.Fatalf("Get from another workspace: %v, want argocd.not_found", err)
	}
	other, err := f.svc.List(t.Context(), "ws-2")
	if err != nil || len(other.Profiles) != 1 {
		t.Fatalf("List(ws-2) = %+v, %v; want only the global profile", other, err)
	}
}

func TestArgoProfileLimit(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	for i := range MaxProfiles {
		p := f.local("p" + string(rune('A'+i/26)) + string(rune('a'+i%26)))
		f.save(&p, "")
	}
	p := f.local("one-too-many")
	_, err := f.svc.Save(t.Context(), &SaveInput{Profile: p})
	wantCode(t, err, errcode.ArgoCDInvalidProfile)
}

func TestArgoTwoProfilesMayShareABaseURL(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	a, b := f.local("alice"), f.local("bob")
	a.Username, b.Username = "alice", "bob"
	f.save(&a, "x")
	f.save(&b, "y")
}

func TestArgoSaveModes(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	forever := f.local("forever")
	if got := f.save(&forever, testPassword); !got.HasSecret || f.secrets.count() != 1 {
		t.Fatalf("FOREVER: has_secret=%v stored=%d, want a stored secret", got.HasSecret, f.secrets.count())
	}
	restart := f.local("restart")
	restart.SaveMode = SaveUntilRestart
	if got := f.save(&restart, testPassword); !got.HasSecret || f.secrets.count() != 1 {
		t.Fatalf("UNTIL_RESTART: has_secret=%v stored=%d, want RAM only", got.HasSecret, f.secrets.count())
	}
	never := f.local("never")
	never.SaveMode = SaveNever
	if got := f.save(&never, testPassword); got.HasSecret || f.secrets.count() != 1 {
		t.Fatalf("NEVER: has_secret=%v stored=%d, want nothing kept", got.HasSecret, f.secrets.count())
	}
	// Switching FOREVER to NEVER removes the stored secret.
	forever.ID = f.mustID("forever")
	forever.SaveMode = SaveNever
	if _, err := f.svc.Save(t.Context(), &SaveInput{Profile: forever}); err != nil {
		t.Fatal(err)
	}
	if f.secrets.count() != 0 {
		t.Fatalf("stored = %d after switching to NEVER, want 0", f.secrets.count())
	}
	both := f.local("both")
	_, err := f.svc.Save(t.Context(), &SaveInput{Profile: both, Secret: redact.NewSecret("a"), ClearSecret: true})
	wantCode(t, err, errcode.ArgoCDInvalidProfile)
}

func (f *fixture) mustID(name string) string {
	f.t.Helper()
	l, err := f.svc.List(f.t.Context(), "")
	if err != nil {
		f.t.Fatal(err)
	}
	for i := range l.Profiles {
		if l.Profiles[i].Name == name {
			return l.Profiles[i].ID
		}
	}
	f.t.Fatalf("no profile %q", name)
	return ""
}

func TestArgoLockedVaultListsMetadataOnly(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := f.local("meta")
	p.Group, p.EnvLabel = "ops", "stg"
	saved := f.save(&p, testPassword)
	f.vault.Lock()
	got, err := f.svc.List(t.Context(), "")
	if err != nil {
		t.Fatal(err)
	}
	want := Profile{ID: saved.ID, Name: "meta", EnvLabel: "stg", Group: "ops", Scope: Scope{Kind: ScopeGlobal}}
	if !got.DetailsWithheld || len(got.Profiles) != 1 || got.Profiles[0].BaseURL != "" || got.Profiles[0].ID != want.ID ||
		got.Profiles[0].EnvLabel != "stg" || got.Profiles[0].Group != "ops" {
		t.Fatalf("locked list = %+v", got)
	}
	_, err = f.svc.Get(t.Context(), saved.ID, "")
	wantCode(t, err, errcode.FailedPrecondition)
	_, err = f.svc.Connect(t.Context(), saved.ID, "")
	wantCode(t, err, errcode.FailedPrecondition)
}

func TestArgoChangingEndpointDropsTheLiveSession(t *testing.T) {
	t.Parallel()
	for name, mutate := range map[string]func(*Profile){
		"username": func(p *Profile) { p.Username = "other" },
		"base_url": func(p *Profile) { p.BaseURL = "http://127.0.0.1:1" },
		"mode":     func(p *Profile) { p.AuthMode = AuthAPIToken },
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			f := newFixture(t)
			p := f.local("live")
			saved := f.save(&p, testPassword)
			f.connect(saved.ID)
			mutate(&saved)
			if _, err := f.svc.Save(t.Context(), &SaveInput{Profile: saved}); err != nil {
				t.Fatal(err)
			}
			st, err := f.svc.GetAuthStatus(t.Context(), saved.ID, "")
			if err != nil || st.State != StateDisconnected {
				t.Fatalf("status = %+v, %v; want disconnected", st, err)
			}
			if f.svc.Redactor().Known() != 0 {
				t.Fatal("the redactor still knows the old token")
			}
		})
	}
	t.Run("rename keeps it", func(t *testing.T) {
		t.Parallel()
		f := newFixture(t)
		p := f.local("keep")
		saved := f.save(&p, testPassword)
		f.connect(saved.ID)
		saved.Name, saved.Group = "renamed", "g"
		if _, err := f.svc.Save(t.Context(), &SaveInput{Profile: saved}); err != nil {
			t.Fatal(err)
		}
		if st, _ := f.svc.GetAuthStatus(t.Context(), saved.ID, ""); st.State != StateConnected {
			t.Fatalf("state = %q, want connected", st.State)
		}
	})
}
