package app

import (
	"encoding/json"
	"errors"
	"strconv"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/database"
	"github.com/syurodev/fugue/internal/sshconn"
	"github.com/syurodev/fugue/internal/uiactions"
)

func (h *uiHost) saveDB(t *testing.T, name string, mutate func(c *DBConnection)) DBConnection {
	t.Helper()
	cfg := dbTestConnection(name)
	cfg.SaveMode = database.SaveNever
	cfg.Scope = DBScope{Kind: database.ScopeWorkspace, WorkspaceID: uiWS1}
	if mutate != nil {
		mutate(&cfg)
	}
	saved, err := h.hp.rt.databaseService.Save(t.Context(), testAppPrincipal, &DBSaveInput{Config: cfg})
	if err != nil {
		t.Fatal(err)
	}
	return saved
}

func (h *uiHost) sshID(t *testing.T, name string) string {
	t.Helper()
	listing, err := h.ssh.svc.List(t.Context(), uiWS1)
	if err != nil {
		t.Fatal(err)
	}
	for i := range listing.Configs {
		if listing.Configs[i].Name == name {
			return listing.Configs[i].ID
		}
	}
	t.Fatalf("no ssh configuration %q", name)
	return ""
}

func (h *uiHost) openDB(t *testing.T, id string) {
	t.Helper()
	h.clk.Advance(uiactions.RateWindow)
	if _, err := h.svc.Open(t.Context(), uiSess, uiScreenDatabase, id); err != nil {
		t.Fatal(err)
	}
}

func wantInvalid(t *testing.T, name string, err error, field string) {
	t.Helper()
	var refused *uiactions.Error
	if !errors.As(err, &refused) || refused.Code != uiactions.CodeInvalidValue || refused.Field != field {
		t.Errorf("%s: error = %v, want invalid_value on %q", name, err, field)
	}
}

func entries(n int) string {
	out := make([]string, n)
	for i := range out {
		out[i] = "s" + strconv.Itoa(i)
	}
	return strings.Join(out, ",")
}

type refusedDraft struct {
	draft uiactions.Draft
	field string
}

// databaseRefusals is every field and value the screen refuses on a new form.
func databaseRefusals() map[string]refusedDraft {
	return map[string]refusedDraft{
		"unknown engine":              {uiactions.Draft{fEngine: "mongodb"}, fEngine},
		"engine in upper case":        {uiactions.Draft{fEngine: "POSTGRES"}, fEngine},
		"global scope":                {uiactions.Draft{fScope: "Global"}, fScope},
		"scope in lower case":         {uiactions.Draft{fScope: strings.ToLower(scopeWorkspace)}, fScope},
		"save forever":                {uiactions.Draft{fSaveMode: saveForever}, fSaveMode},
		"save mode in lower case":     {uiactions.Draft{fSaveMode: strings.ToLower(saveNever)}, fSaveMode},
		"always save mode":            {uiactions.Draft{fSaveMode: "ALWAYS"}, fSaveMode},
		"auth that is not known":      {uiactions.Draft{fAuth: authKeyFile}, fAuth},
		"option host":                 {uiactions.Draft{fHost: optionHost}, fHost},
		"bidi host":                   {uiactions.Draft{fHost: hostRemote + bidiOverride}, fHost},
		"port out of range":           {uiactions.Draft{fPort: json.Number("70000")}, fPort},
		"port zero":                   {uiactions.Draft{fPort: json.Number("0")}, fPort},
		"user with a control":         {uiactions.Draft{fUser: "app\x07user"}, fUser},
		"name with margins":           {uiactions.Draft{fName: " padded"}, fName},
		"relative ca path":            {uiactions.Draft{fCAPath: "ca.pem"}, fCAPath},
		"parent key path":             {uiactions.Draft{fKeyPath: "../key.pem"}, fKeyPath},
		"bidi cert path":              {uiactions.Draft{fCertPath: "/home/u/" + bidiOverride + "cert"}, fCertPath},
		"ssl mode not known":          {uiactions.Draft{fSSLMode: "verify_full"}, fSSLMode},
		"cert without key":            {uiactions.Draft{fCertPath: "/etc/ssl/client.pem"}, fCertPath},
		"key without cert":            {uiactions.Draft{fKeyPath: "/etc/ssl/client.key"}, fKeyPath},
		"tunnel that is missing":      {uiactions.Draft{fSSHConfig: nameNobody}, fSSHConfig},
		"tunnel of another workspace": {uiactions.Draft{fSSHConfig: "foreign"}, fSSHConfig},
		"tunnel that is ambiguous":    {uiactions.Draft{fSSHConfig: "twin"}, fSSHConfig},
		"comment with a newline":      {uiactions.Draft{fComment: newlineText}, fComment},
		"comment too long":            {uiactions.Draft{fComment: strings.Repeat("a", 1100)}, fComment},
		"empty schema entry":          {uiactions.Draft{fSchema: "public,,audit"}, fSchema},
		"padded schema entry":         {uiactions.Draft{fSchema: "public, audit"}, fSchema},
		"too many schema entries":     {uiactions.Draft{fSchema: entries(65)}, fSchema},
		"disable on a remote host":    {uiactions.Draft{fHost: hostRemote, fSSLMode: sslDisable}, fSSLMode},
		"disable with no host":        {uiactions.Draft{fSSLMode: sslDisable}, fSSLMode},
		"disable through a tunnel":    {uiactions.Draft{fHost: hostLocal, fSSHConfig: nameBastion, fSSLMode: sslDisable}, fSSLMode},
		"disable on 127.0.0.1 tunnel": {uiactions.Draft{fHost: hostLoopback, fSSHConfig: nameBastion, fSSLMode: sslDisable}, fSSLMode},
	}
}

func TestUIAE14DatabaseScreenRefusesEveryBadFieldAndValue(t *testing.T) {
	t.Parallel()
	h := newUIHost(t)
	h.saveSSH(t, nameBastion, SSHScope{Kind: sshconn.ScopeWorkspace, WorkspaceID: uiWS1}, nil, "")
	h.saveSSH(t, "twin", SSHScope{Kind: sshconn.ScopeGlobal}, nil, "")
	h.saveSSH(t, "twin", SSHScope{Kind: sshconn.ScopeWorkspace, WorkspaceID: uiWS1}, nil, "")
	h.saveSSH(t, "foreign", SSHScope{Kind: sshconn.ScopeWorkspace, WorkspaceID: uiWS2}, nil, "")
	for name, c := range databaseRefusals() {
		wantInvalid(t, name, h.prefillDB(t, c.draft), c.field)
	}
}

func TestUIAE14DatabaseScreenAcceptsWhatTheFormMayHold(t *testing.T) {
	t.Parallel()
	h := newUIHost(t)
	h.saveSSH(t, nameBastion, SSHScope{Kind: sshconn.ScopeWorkspace, WorkspaceID: uiWS1}, nil, "")
	for name, draft := range map[string]uiactions.Draft{
		"engine":                {fEngine: "mysql"},
		"workspace scope":       {fScope: scopeWorkspace},
		"never":                 {fSaveMode: saveNever},
		"until restart":         {fSaveMode: saveUntil},
		"disable on loopback":   {fHost: hostLocal, fSSLMode: sslDisable},
		"disable on 127.0.0.1":  {fHost: hostLoopback, fSSLMode: sslDisable},
		"require remote":        {fHost: hostRemote, fSSLMode: sslRequire},
		"verify through tunnel": {fHost: hostLocal, fSSHConfig: nameBastion, fSSLMode: "verify-full"},
		"cert and key":          {fCertPath: "/etc/ssl/c.pem", fKeyPath: "~/key.pem"},
		"schema filter":         {fSchema: "public,audit*"},
		"full draft": {
			fName: "orders", fEngine: "postgres", fHost: hostRemote, fPort: json.Number("5432"), fDatabase: "orders", fUser: "orders_ro",
			fAuth: "user_password", fSSHConfig: nameBastion, fSSLMode: "verify-ca", fCAPath: "/etc/ssl/ca.pem", fComment: "read only",
		},
	} {
		if err := h.prefillDB(t, draft); err != nil {
			t.Errorf("%s: %v", name, err)
		}
	}
}

func TestUIAE05DatabaseScreenNeverTakesTheLabelTheColourOrAPassword(t *testing.T) {
	t.Parallel()
	h := newUIHost(t)
	sc, ok := h.svc.Registry().Lookup(uiScreenDatabase)
	if !ok {
		t.Fatal("database.connection is not registered")
	}
	registered := make([]string, 0, len(sc.Fields))
	for i := range sc.Fields {
		registered = append(registered, sc.Fields[i].Name)
	}
	want := []string{fName, fEngine, fHost, fPort, fDatabase, fUser, fAuth, fSSHConfig, fSSLMode, fCAPath, fCertPath, fKeyPath, fComment, fSchema, fSaveMode, fScope}
	if !sameElements(registered, want) {
		t.Fatalf("fields = %v, want %v", registered, want)
	}
	for _, name := range []string{fPassword, fKeyPassword, "client_key_password", "token", "secret", "passphrase"} {
		wantUIRefusal(t, h.prefillDB(t, uiactions.Draft{name: "x"}), uiactions.CodeSecretField)
	}
	for _, name := range []string{fEnvironment, "env_label", fLabel, fColor, "colour", "warn_before_prod_writes", "sensitive_columns"} {
		wantUIRefusal(t, h.prefillDB(t, uiactions.Draft{name: "x"}), uiactions.CodeUnknownField)
	}
	// A screen that tries to register a secret-looking field never starts.
	bad := uiactions.Screen{ID: "database.bad", Title: "x", Module: "database", Fields: []uiactions.Field{{Name: fKeyPassword, Type: uiactions.TypeText}}}
	if err := uiactions.NewRegistry().RegisterModule("database", []uiactions.Screen{bad}); err == nil {
		t.Fatal("a secret field was registered")
	}
}

func sameElements(a, b []string) bool {
	if len(a) != len(b) {
		return false
	}
	seen := make(map[string]int, len(a))
	for _, x := range a {
		seen[x]++
	}
	for _, x := range b {
		seen[x]--
	}
	for _, n := range seen {
		if n != 0 {
			return false
		}
	}
	return true
}

func TestUIAE04DatabaseEditChecksTheSavedConnection(t *testing.T) {
	t.Parallel()
	h := newUIHost(t)
	h.saveSSH(t, nameBastion, SSHScope{Kind: sshconn.ScopeWorkspace, WorkspaceID: uiWS1}, nil, "")
	local := h.saveDB(t, "local", func(c *DBConnection) {
		c.Host = hostLocal
		c.SSL = DBSSL{Mode: database.SSLDisable}
	})
	remote := h.saveDB(t, "remote", nil)
	tunneled := h.saveDB(t, "tunneled", func(c *DBConnection) {
		c.Host = hostLocal
		c.SSHConfigID = h.sshID(t, nameBastion)
		c.SSL = DBSSL{Mode: database.SSLRequire}
	})
	foreign := h.saveDB(t, "foreign", func(c *DBConnection) { c.Scope = DBScope{Kind: database.ScopeWorkspace, WorkspaceID: uiWS2} })

	for _, id := range []string{foreign.ID, "no-such-id"} {
		h.clk.Advance(uiactions.RateWindow)
		_, err := h.svc.Open(t.Context(), uiSess, uiScreenDatabase, id)
		wantUIRefusal(t, err, uiactions.CodeItemNotVisible)
	}

	h.openDB(t, local.ID)
	if err := h.prefillDB(t, uiactions.Draft{fPort: json.Number("5433")}); err != nil {
		t.Errorf("a port on a loopback item: %v", err)
	}
	wantInvalid(t, "tunnel added to a loopback item with ssl disabled", h.prefillDB(t, uiactions.Draft{fSSHConfig: nameBastion}), fSSLMode)
	wantInvalid(t, "host moved off loopback with ssl disabled", h.prefillDB(t, uiactions.Draft{fHost: hostRemote}), fSSLMode)
	if err := h.prefillDB(t, uiactions.Draft{fHost: hostRemote, fSSLMode: sslRequire}); err != nil {
		t.Errorf("host moved with ssl required: %v", err)
	}

	h.openDB(t, remote.ID)
	wantInvalid(t, "disable on a saved remote host", h.prefillDB(t, uiactions.Draft{fSSLMode: sslDisable}), fSSLMode)
	if err := h.prefillDB(t, uiactions.Draft{fSSLMode: "verify-full"}); err != nil {
		t.Errorf("verify-full on a saved remote host: %v", err)
	}

	h.openDB(t, tunneled.ID)
	wantInvalid(t, "disable on a saved loopback host that is tunneled", h.prefillDB(t, uiactions.Draft{fSSLMode: sslDisable}), fSSLMode)
	wantInvalid(t, "cert with a saved connection that has no key", h.prefillDB(t, uiactions.Draft{fCertPath: "/etc/ssl/c.pem"}), fCertPath)
}

func TestUIAE04DatabaseScreenWaitsForTheVault(t *testing.T) {
	t.Parallel()
	h := newUIHost(t)
	h.hp.Vault().Lock()
	wantUIRefusal(t, h.prefillDB(t, uiactions.Draft{fName: "x"}), uiactions.CodeVaultLocked)
}
