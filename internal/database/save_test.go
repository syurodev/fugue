package database

import (
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
)

// DB-E04: a new connection has no default label, and Save refuses one without.
func TestDBE04SaveRefusesAConnectionWithoutALabel(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("a")
	c.EnvLabel = ""
	_, err := f.svc.Save(t.Context(), &SaveInput{Config: c})
	wantCode(t, err, errcode.DatabaseInvalidConnection)
	if !strings.Contains(err.Error(), "label") {
		t.Fatalf("the refusal does not name the label: %v", err)
	}
	for _, label := range []string{"has space", "semi;colon", strings.Repeat("x", 33), "ünï"} {
		c.EnvLabel = label
		_, err = f.svc.Save(t.Context(), &SaveInput{Config: c})
		wantCode(t, err, errcode.DatabaseInvalidConnection)
	}
}

// DB-E04: labels are stored lower-case; every label but dev, uat and stg,
// custom ones included, is treated like prod.
func TestDBE04UnknownLabelsAreProdLike(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	cases := map[string]bool{labelDev: false, "uat": false, "stg": false, labelProd: true, "qa": true, "staging": true, "sandbox-2": true, "PROD": true, "Dev": false}
	i := 0
	for label, want := range cases {
		i++
		c := pgConn("c" + strings.Repeat("x", i))
		c.EnvLabel = label
		saved := f.save(&c)
		if saved.EnvLabel != strings.ToLower(label) {
			t.Errorf("label %q stored as %q", label, saved.EnvLabel)
		}
		if got := saved.ProdLike(); got != want {
			t.Errorf("ProdLike(%q) = %v, want %v", label, got, want)
		}
	}
}

func TestSSLModeDefaultsByHost(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	cases := []struct {
		host string
		want SSLMode
	}{
		{testHost, SSLRequire},
		{"10.0.0.5", SSLRequire},
		{testLocalhost, SSLDisable},
		{"LOCALHOST", SSLDisable},
		{testLoopbackIP, SSLDisable},
		{"127.9.9.9", SSLDisable},
		{"::1", SSLDisable},
		{"2001:db8::1", SSLRequire},
	}
	for i, tc := range cases {
		c := pgConn("c" + strings.Repeat("x", i+1))
		c.Host = tc.host
		if got := f.save(&c).SSL.Mode; got != tc.want {
			t.Errorf("default for %q = %q, want %q", tc.host, got, tc.want)
		}
	}
	// The user can still choose.
	c := pgConn("explicit")
	c.SSL.Mode = SSLVerifyFull
	if got := f.save(&c); got.SSL.Mode != SSLVerifyFull {
		t.Errorf("explicit mode lost: %q", got.SSL.Mode)
	}
	c = pgConn("off")
	c.SSL = SSL{Mode: SSLDisable, CAPath: testCAPath}
	if got := f.save(&c); got.SSL.CAPath != "" {
		t.Errorf("a disabled SSL kept a path: %+v", got.SSL)
	}
}

func TestSaveValidation(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	mut := map[string]func(*Connection){
		"empty name":        func(c *Connection) { c.Name = "" },
		"padded name":       func(c *Connection) { c.Name = " a" },
		"control in name":   func(c *Connection) { c.Name = "a\x00b" },
		"bidi in name":      func(c *Connection) { c.Name = "a\u202eb" },
		"unknown engine":    func(c *Connection) { c.Engine = "oracle" },
		"empty host":        func(c *Connection) { c.Host = "" },
		"dash host":         func(c *Connection) { c.Host = "-oProxyCommand" },
		"space host":        func(c *Connection) { c.Host = "a b" },
		"url host":          func(c *Connection) { c.Host = "a/b" },
		"bad ipv6":          func(c *Connection) { c.Host = "a:b" },
		"port low":          func(c *Connection) { c.Port = -1 },
		"port high":         func(c *Connection) { c.Port = 70000 },
		"empty user":        func(c *Connection) { c.User = "" },
		"long database":     func(c *Connection) { c.Database = strings.Repeat("d", 129) },
		"bad auth":          func(c *Connection) { c.Auth = "kerberos" },
		"bad save mode":     func(c *Connection) { c.SaveMode = "SOMETIMES" },
		"bad ssl mode":      func(c *Connection) { c.SSL.Mode = "maybe" },
		"relative ca":       func(c *Connection) { c.SSL.CAPath = "certs/ca.pem" },
		"control in ca":     func(c *Connection) { c.SSL.CAPath = "/etc/\x01ca.pem" },
		"cert without key":  func(c *Connection) { c.SSL.CertPath = testCertPath },
		"key without cert":  func(c *Connection) { c.SSL.KeyPath = testKeyPath },
		"bad color":         func(c *Connection) { c.Color = "red" },
		"long comment":      func(c *Connection) { c.Comment = strings.Repeat("c", 1001) },
		"control comment":   func(c *Connection) { c.Comment = "a\x07" },
		"empty filter":      func(c *Connection) { c.SchemaFilter = []string{""} },
		"too many filters":  func(c *Connection) { c.SchemaFilter = make([]string, 65) },
		"long pattern":      func(c *Connection) { c.SensitiveColumns = []string{strings.Repeat("p", 513)} },
		"global with ws id": func(c *Connection) { c.Scope.WorkspaceID = "ws" },
		"ws without id":     func(c *Connection) { c.Scope = Scope{Kind: ScopeWorkspace} },
		"unknown scope":     func(c *Connection) { c.Scope = Scope{Kind: "team"} },
		"control in ws id":  func(c *Connection) { c.Scope = Scope{Kind: ScopeWorkspace, WorkspaceID: "w\x00"} },
		"unknown ssh":       func(c *Connection) { c.SSHConfigID = testNope },
	}
	for name, m := range mut {
		c := pgConn("v")
		m(&c)
		_, err := f.svc.Save(t.Context(), &SaveInput{Config: c})
		if errcode.CodeOf(err) != errcode.DatabaseInvalidConnection {
			t.Errorf("%s: code = %q (%v), want invalid_connection", name, errcode.CodeOf(err), err)
		}
	}
	// The defaults: port by engine, comment with newlines, a good color.
	c := pgConn("ok")
	c.Engine, c.Port, c.Color, c.Comment = EngineMySQL, 0, "#A1b2C3", "line one\nline two"
	if got := f.save(&c); got.Port != 3306 {
		t.Errorf("mysql default port = %d", got.Port)
	}
	c = pgConn("ok-pg")
	c.Port = 0
	if got := f.save(&c); got.Port != 5432 {
		t.Errorf("postgres default port = %d", got.Port)
	}
}

func TestSaveNameUniquePerScope(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("dup")
	f.save(&c)
	_, err := f.svc.Save(t.Context(), &SaveInput{Config: c})
	wantCode(t, err, errcode.DatabaseNameTaken)
	w := wsConn("dup", testWS)
	f.save(&w)
	// Renaming onto a taken name is refused too.
	other := pgConn("other")
	saved := f.save(&other)
	saved.Name = "dup"
	_, err = f.svc.Save(t.Context(), &SaveInput{Config: saved})
	wantCode(t, err, errcode.DatabaseNameTaken)
}

func TestSaveUpdateKeepsCreatedAtAndRefusesScopeChange(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("a")
	saved := f.save(&c)
	f.clk.Advance(time.Hour)
	saved.Host = testOtherHost
	saved.Name = "renamed"
	again, err := f.svc.Save(t.Context(), &SaveInput{Config: saved})
	if err != nil {
		t.Fatal(err)
	}
	if !again.CreatedAt.Equal(saved.CreatedAt) || !again.UpdatedAt.After(saved.UpdatedAt) {
		t.Errorf("timestamps: created %v -> %v, updated %v -> %v", saved.CreatedAt, again.CreatedAt, saved.UpdatedAt, again.UpdatedAt)
	}
	got, err := f.svc.Get(t.Context(), saved.ID, "")
	if err != nil || got.Host != testOtherHost || got.Name != "renamed" {
		t.Fatalf("Get = %+v, %v", got, err)
	}
	moved := again
	moved.Scope = Scope{Kind: ScopeWorkspace, WorkspaceID: testWS}
	_, err = f.svc.Save(t.Context(), &SaveInput{Config: moved})
	wantCode(t, err, errcode.DatabaseInvalidConnection)
	missing := again
	missing.ID = testNope
	_, err = f.svc.Save(t.Context(), &SaveInput{Config: missing})
	wantCode(t, err, errcode.DatabaseNotFound)
}

func TestSaveRefusesBeyondTheScopeLimit(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("first")
	f.save(&c)
	if _, err := f.db.ExecContext(t.Context(), `INSERT INTO database_connections (connection_id, scope_kind, scope_id, name, ssh_config_id, key_id, sealed_body, created_at, updated_at)
		WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 600)
		SELECT 'x' || i, 'global', '', 'filler ' || i, '', 'v1', x'00', 0, 0 FROM n LIMIT 511`); err != nil {
		t.Fatal(err)
	}
	c2 := pgConn("one too many")
	_, err := f.svc.Save(t.Context(), &SaveInput{Config: c2})
	wantCode(t, err, errcode.DatabaseInvalidConnection)
}

// ---- Secrets by save mode (DB-09) ----

func TestDB09SaveModeForeverWritesTheSecretStore(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("a")
	saved := f.saveWithPassword(&c)
	if !saved.HasPassword || f.secrets.count() != 1 {
		t.Fatalf("Save = %+v; store holds %d", saved, f.secrets.count())
	}
	if _, inRAM := f.memoryPassword(saved.ID); inRAM {
		t.Fatal("a FOREVER password also sits in RAM")
	}
	// An update without a password keeps the stored one.
	saved.Host = testOtherHost
	again, err := f.svc.Save(t.Context(), &SaveInput{Config: saved})
	if err != nil || !again.HasPassword || f.secrets.count() != 1 {
		t.Fatalf("update = %+v, %v; stored %d", again, err, f.secrets.count())
	}
	// It survives a restart: the reference is in the sealed record.
	if got, getErr := f.build().Get(t.Context(), saved.ID, ""); getErr != nil || !got.HasPassword {
		t.Fatalf("after restart = %+v, %v", got, getErr)
	}
	// Clearing removes it.
	cleared, err := f.svc.Save(t.Context(), &SaveInput{Config: saved, ClearPassword: true})
	if err != nil || cleared.HasPassword || f.secrets.count() != 0 {
		t.Fatalf("clear = %+v, %v; stored %d", cleared, err, f.secrets.count())
	}
}

func TestDB09SaveModeUntilRestartKeepsThePasswordInRAMOnly(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("a")
	c.SaveMode = SaveUntilRestart
	saved := f.saveWithPassword(&c)
	if !saved.HasPassword || f.secrets.count() != 0 {
		t.Fatalf("Save = %+v; store holds %d", saved, f.secrets.count())
	}
	if v, ok := f.memoryPassword(saved.ID); !ok || v != testPassword {
		t.Fatalf("RAM = %q, %v", v, ok)
	}
	// A restart drops it.
	if got, err := f.build().Get(t.Context(), saved.ID, ""); err != nil || got.HasPassword {
		t.Fatalf("after restart = %+v, %v", got, err)
	}
	// A lock drops it too, and the unlocked vault no longer reports it.
	f.vault.Lock()
	cheapvault.Unlock(t, f.vault)
	if _, ok := f.memoryPassword(saved.ID); ok {
		t.Fatal("an UNTIL_RESTART password survived a vault lock")
	}
	if got, err := f.svc.Get(t.Context(), saved.ID, ""); err != nil || got.HasPassword {
		t.Fatalf("after lock = %+v, %v", got, err)
	}
}

func TestDB09SaveModeNeverDropsThePassword(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("a")
	c.SaveMode = SaveNever
	saved := f.saveWithPassword(&c)
	if saved.HasPassword || f.secrets.count() != 0 {
		t.Fatalf("Save = %+v; store holds %d", saved, f.secrets.count())
	}
	if _, ok := f.memoryPassword(saved.ID); ok {
		t.Fatal("a NEVER password was kept")
	}
	// Moving a saved connection to NEVER removes the stored password.
	f2 := pgConn("b")
	forever := f.saveWithPassword(&f2)
	forever.SaveMode = SaveNever
	if got, err := f.svc.Save(t.Context(), &SaveInput{Config: forever}); err != nil || got.HasPassword || f.secrets.count() != 0 {
		t.Fatalf("switch to NEVER = %+v, %v; stored %d", got, err, f.secrets.count())
	}
}

func TestSecretPlanRefusals(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("a")
	big := redact.NewSecret(strings.Repeat("p", MaxSecretBytes+1))
	_, err := f.svc.Save(t.Context(), &SaveInput{Config: c, Secrets: Secrets{Password: big}})
	wantCode(t, err, errcode.DatabaseInvalidConnection)
	_, err = f.svc.Save(t.Context(), &SaveInput{Config: c, Secrets: Secrets{Password: redact.NewSecret("x")}, ClearPassword: true})
	wantCode(t, err, errcode.DatabaseInvalidConnection)
	none := pgConn("none")
	none.Auth = AuthNone
	_, err = f.svc.Save(t.Context(), &SaveInput{Config: none, Secrets: Secrets{Password: redact.NewSecret("x")}})
	wantCode(t, err, errcode.DatabaseInvalidConnection)
	// A key password without a client key is refused.
	_, err = f.svc.Save(t.Context(), &SaveInput{Config: c, Secrets: Secrets{KeyPassword: redact.NewSecret("x")}})
	wantCode(t, err, errcode.DatabaseInvalidConnection)
}

func TestKeyPasswordFollowsTheSameModes(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("a")
	c.SSL = SSL{Mode: SSLVerifyFull, CertPath: testCertPath, KeyPath: testKeyPath}
	saved, err := f.svc.Save(t.Context(), &SaveInput{Config: c, Secrets: Secrets{Password: redact.NewSecret(testPassword), KeyPassword: redact.NewSecret("key-pass")}})
	if err != nil || !saved.HasPassword || !saved.HasKeyPassword || f.secrets.count() != 2 {
		t.Fatalf("Save = %+v, %v; store holds %d", saved, err, f.secrets.count())
	}
	if err := f.svc.Delete(t.Context(), saved.ID, ""); err != nil || f.secrets.count() != 0 {
		t.Fatalf("Delete = %v; store holds %d", err, f.secrets.count())
	}
}

func TestSaveSecretStoreFailureCarriesOnlyTheCode(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	f.secrets.putErr = errcode.Wrap(errcode.Unavailable, "backend", errTestBackend{})
	c := pgConn("a")
	_, err := f.svc.Save(t.Context(), &SaveInput{Config: c, Secrets: Secrets{Password: redact.NewSecret(testPassword)}})
	wantCode(t, err, errcode.Unavailable)
	if strings.Contains(err.Error(), "backend") || strings.Contains(err.Error(), testPassword) {
		t.Fatalf("the store's cause travelled with the error: %v", err)
	}
	l, listErr := f.svc.List(t.Context(), "")
	if listErr != nil || len(l.Connections) != 0 {
		t.Fatalf("a connection was written although its secret failed: %+v, %v", l, listErr)
	}
}

type errTestBackend struct{}

func (errTestBackend) Error() string { return "backend detail" }

// A failed commit of an update must delete the secret record the save created.
func TestSaveFailedCommitDeletesTheNewSecretRecord(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("a")
	c.SaveMode = SaveNever
	saved := f.save(&c)
	saved.SaveMode = SaveForever
	f.secrets.onPut = func() {
		if _, err := f.db.ExecContext(t.Context(), `DROP TABLE database_connections`); err != nil {
			t.Error(err)
		}
	}
	if _, err := f.svc.Save(t.Context(), &SaveInput{Config: saved, Secrets: Secrets{Password: redact.NewSecret(testPassword)}}); err == nil {
		t.Fatal("expected the commit to fail")
	}
	if n := f.secrets.count(); n != 0 {
		t.Fatalf("%d secret record(s) orphaned by a failed update", n)
	}
}

// hookClock runs a function the first time Now is called after it is armed.
type hookClock struct {
	clock.Clock
	hook func()
}

func (h *hookClock) Now() time.Time {
	if hook := h.hook; hook != nil {
		h.hook = nil
		hook()
	}
	return h.Clock.Now()
}

// A lock and unlock between a save's start and its apply step must not leave an
// UNTIL_RESTART password behind.
func TestSaveLockUnlockDuringSaveDropsTheRAMPassword(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	hc := &hookClock{Clock: f.clk}
	f.opts.Clock = hc
	f.svc = f.build()
	c := pgConn("a")
	c.SaveMode = SaveUntilRestart
	hc.hook = func() {
		f.vault.Lock()
		cheapvault.Unlock(t, f.vault)
	}
	saved := f.saveWithPassword(&c)
	if saved.HasPassword {
		t.Fatal("save reported a password that a lock should have dropped")
	}
	if _, ok := f.memoryPassword(saved.ID); ok {
		t.Fatal("an UNTIL_RESTART password survived a lock and unlock during Save")
	}
}

// ---- Scope and visibility ----

// DB-19 and DB-E28: a Global connection may use only a Global SSH
// configuration; a Workspace one may use a Global one or its own workspace's.
func TestDBE28GlobalConnectionRefusesAWorkspaceSSHConfig(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	g := pgConn("g")
	g.SSHConfigID = testSSHWorkspace
	_, err := f.svc.Save(t.Context(), &SaveInput{Config: g})
	wantCode(t, err, errcode.DatabaseInvalidConnection)
	g.SSHConfigID = testSSHGlobal
	f.save(&g)
	w := wsConn("w1", testWS)
	w.SSHConfigID = testSSHWorkspace
	f.save(&w)
	w2 := wsConn("w2", testWS)
	w2.SSHConfigID = testSSHGlobal
	f.save(&w2)
	// A workspace connection of another workspace cannot see ws-1's config.
	other := wsConn("w3", "ws-2")
	other.SSHConfigID = testSSHWorkspace
	_, err = f.svc.Save(t.Context(), &SaveInput{Config: other})
	wantCode(t, err, errcode.DatabaseInvalidConnection)
}

func TestSaveWithoutTunnelsRefusesAnSSHReference(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	f.opts.Tunnels = nil
	svc := f.build()
	c := pgConn("a")
	c.SSHConfigID = testSSHGlobal
	_, err := svc.Save(t.Context(), &SaveInput{Config: c})
	wantCode(t, err, errcode.DatabaseInvalidConnection)
}

func TestWorkspaceConnectionsAreVisibleOnlyFromTheirWorkspace(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	g := pgConn("g")
	f.save(&g)
	w := wsConn("w", testWS)
	ws := f.saveWithPassword(&w)
	list := func(ws string) []string {
		l, err := f.svc.List(t.Context(), ws)
		if err != nil {
			t.Fatal(err)
		}
		names := make([]string, 0, len(l.Connections))
		for i := range l.Connections {
			names = append(names, l.Connections[i].Name)
		}
		return names
	}
	if got := list(testWS); len(got) != 2 {
		t.Errorf("ws-1 sees %v", got)
	}
	if got := list("ws-2"); len(got) != 1 || got[0] != "g" {
		t.Errorf("ws-2 sees %v", got)
	}
	if got := list(""); len(got) != 1 {
		t.Errorf("no workspace sees %v", got)
	}
	ctx := t.Context()
	if _, err := f.svc.Get(ctx, ws.ID, "ws-2"); errcode.CodeOf(err) != errcode.DatabaseNotFound {
		t.Errorf("Get from another workspace = %v", err)
	}
	if _, err := f.svc.Duplicate(ctx, ws.ID, "ws-2", ""); errcode.CodeOf(err) != errcode.DatabaseNotFound {
		t.Errorf("Duplicate from another workspace = %v", err)
	}
	if err := f.svc.Delete(ctx, ws.ID, "ws-2"); errcode.CodeOf(err) != errcode.DatabaseNotFound {
		t.Errorf("Delete from another workspace = %v", err)
	}
	if _, err := f.svc.ListDatabases(ctx, ws.ID, "ws-2"); errcode.CodeOf(err) != errcode.DatabaseNotFound {
		t.Errorf("ListDatabases from another workspace = %v", err)
	}
	never := wsConn("n", testWS)
	never.SaveMode = SaveNever
	n := f.save(&never)
	err := f.svc.ProvideSecret(ctx, n.ID, "ws-2", Secrets{Password: redact.NewSecret("x")})
	wantCode(t, err, errcode.DatabaseNotFound)
}

func TestListWhileLockedWithholdsDetails(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("a")
	f.saveWithPassword(&c)
	f.vault.Lock()
	l, err := f.svc.List(t.Context(), "")
	if err != nil || !l.DetailsWithheld || len(l.Connections) != 1 {
		t.Fatalf("List = %+v, %v", l, err)
	}
	got := l.Connections[0]
	if got.Name != "a" || got.Host != "" || got.User != "" || got.HasPassword {
		t.Fatalf("a locked listing carries details: %+v", got)
	}
	_, err = f.svc.Get(t.Context(), got.ID, "")
	wantCode(t, err, errcode.FailedPrecondition)
	_, err = f.svc.Save(t.Context(), &SaveInput{Config: c})
	wantCode(t, err, errcode.FailedPrecondition)
	wantCode(t, f.svc.Delete(t.Context(), got.ID, ""), errcode.FailedPrecondition)
	_, err = f.svc.Duplicate(t.Context(), got.ID, "", "")
	wantCode(t, err, errcode.FailedPrecondition)
}

// DuplicateConnection never copies the password (owner decision).
func TestDuplicateNeverCopiesThePasswords(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("prod db")
	c.SSL = SSL{Mode: SSLVerifyFull, CertPath: testCertPath, KeyPath: testKeyPath}
	c.EnvLabel, c.Color, c.Comment = labelProd, "#ff0000", "careful"
	c.SensitiveColumns = []string{"public.users.ssn"}
	saved, err := f.svc.Save(t.Context(), &SaveInput{Config: c, Secrets: Secrets{Password: redact.NewSecret(testPassword), KeyPassword: redact.NewSecret("kp")}})
	if err != nil {
		t.Fatal(err)
	}
	cp, err := f.svc.Duplicate(t.Context(), saved.ID, "", "")
	if err != nil {
		t.Fatal(err)
	}
	if cp.Name != "prod db (copy)" || cp.ID == saved.ID || cp.HasPassword || cp.HasKeyPassword {
		t.Fatalf("copy = %+v", cp)
	}
	for name, same := range map[string]bool{
		"label": cp.EnvLabel == labelProd, "color": cp.Color == "#ff0000", "ssl": cp.SSL == saved.SSL,
		"columns": len(cp.SensitiveColumns) == 1, "endpoint": cp.Host == saved.Host,
	} {
		if !same {
			t.Errorf("the copy lost its %s: %+v", name, cp)
		}
	}
	if f.secrets.count() != 2 {
		t.Fatalf("the secret store holds %d, want the original's 2", f.secrets.count())
	}
	got, err := f.svc.Get(t.Context(), cp.ID, "")
	if err != nil || got.HasPassword {
		t.Fatalf("stored copy = %+v, %v", got, err)
	}
}

func TestDuplicateNames(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("prod db")
	saved := f.save(&c)
	for _, want := range []string{"prod db (copy)", "prod db (copy 2)"} {
		cp, err := f.svc.Duplicate(t.Context(), saved.ID, "", "")
		if err != nil || cp.Name != want {
			t.Fatalf("copy = %+v, %v; want %q", cp, err, want)
		}
	}
	named, err := f.svc.Duplicate(t.Context(), saved.ID, "", "mine")
	if err != nil || named.Name != "mine" {
		t.Fatalf("named copy = %+v, %v", named, err)
	}
	_, err = f.svc.Duplicate(t.Context(), saved.ID, "", "mine")
	wantCode(t, err, errcode.DatabaseNameTaken)
	_, err = f.svc.Duplicate(t.Context(), saved.ID, "", " bad")
	wantCode(t, err, errcode.DatabaseInvalidConnection)
}

func TestDuplicateNameFitsTheLimit(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn(strings.Repeat("n", MaxNameRunes))
	saved := f.save(&c)
	cp, err := f.svc.Duplicate(t.Context(), saved.ID, "", "")
	if err != nil || len([]rune(cp.Name)) > MaxNameRunes || !strings.HasSuffix(cp.Name, " (copy)") {
		t.Fatalf("copy name %q: %v", cp.Name, err)
	}
}

func TestDeleteRemovesTheRowTheSecretsAndThePool(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("a")
	saved := f.saveWithPassword(&c)
	lease, err := f.svc.Acquire(t.Context(), saved.ID, "")
	if err != nil {
		t.Fatal(err)
	}
	h := f.driver.handle(0)
	if err = f.svc.Delete(t.Context(), saved.ID, ""); err != nil {
		t.Fatal(err)
	}
	awaitClosed(t, h)
	lease.Release()
	if f.secrets.count() != 0 {
		t.Fatalf("secret store holds %d after a delete", f.secrets.count())
	}
	_, err = f.svc.Get(t.Context(), saved.ID, "")
	wantCode(t, err, errcode.DatabaseNotFound)
	wantCode(t, f.svc.Delete(t.Context(), saved.ID, ""), errcode.DatabaseNotFound)
}

// The sealed SSH reference and its column must agree, so a database edit cannot
// repoint a connection at another tunnel.
func TestSSHReferenceColumnIsCoveredBySeal(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("a")
	c.SSHConfigID = testSSHGlobal
	saved := f.save(&c)
	if _, err := f.db.ExecContext(t.Context(), `UPDATE database_connections SET ssh_config_id = 'ssh-other' WHERE connection_id = ?`, saved.ID); err != nil {
		t.Fatal(err)
	}
	_, err := f.svc.Get(t.Context(), saved.ID, "")
	wantCode(t, err, errcode.Internal)
}

func TestBindingIsUnambiguous(t *testing.T) {
	t.Parallel()
	a := binding("id", "workspace", "a:1", "b", "v1")
	b := binding("id", "workspace", "a", "1:b", "v1")
	if a.RecordType == b.RecordType {
		t.Fatalf("two different (scope, name) pairs share the binding %q", a.RecordType)
	}
}

func TestConfigUsersSplitsVisibleFromHidden(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	g := pgConn("g")
	g.SSHConfigID = testSSHGlobal
	f.save(&g)
	w := wsConn("w", testWS)
	w.SSHConfigID = testSSHGlobal
	f.save(&w)
	users, hidden, err := f.svc.ConfigUsers(t.Context(), testSSHGlobal, "ws-2")
	if err != nil || len(users) != 1 || users[0].Name != "g" || users[0].Kind != UserKindDatabase || hidden != 1 {
		t.Fatalf("ConfigUsers = %+v, %d, %v", users, hidden, err)
	}
	users, hidden, err = f.svc.ConfigUsers(t.Context(), testSSHGlobal, testWS)
	if err != nil || len(users) != 2 || hidden != 0 {
		t.Fatalf("ConfigUsers (own workspace) = %+v, %d, %v", users, hidden, err)
	}
}

func TestNewRequiresItsDependencies(t *testing.T) {
	t.Parallel()
	if _, err := New(nil); errcode.CodeOf(err) != errcode.InvalidArgument {
		t.Errorf("New(nil) = %v", err)
	}
	if _, err := New(&Options{}); errcode.CodeOf(err) != errcode.InvalidArgument {
		t.Errorf("New(empty) = %v", err)
	}
}
