package app

import (
	"context"
	"fmt"
	"strconv"

	"github.com/syurodev/fugue/internal/database"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/sshconn"
	"github.com/syurodev/fugue/internal/uiactions"
)

// uiScreenDatabase is the Database connection screen, new or edit (FUG-307).
const uiScreenDatabase = "database.connection"

// The snapshot keys and field names of the screen that more than one place reads.
const (
	uiFieldSSHConfig = "ssh_config"
	uiFieldSSLMode   = "ssl_mode"
	uiFieldCertPath  = "cert_path"
	uiFieldKeyPath   = "key_path"
	uiFieldHost      = "host"
	uiFieldPort      = "port"
)

// maxSchemaFilterBytes bounds the comma separated schema filter an agent sends.
const maxSchemaFilterBytes = 4 << 10

// databaseUIScreen is the connection form's screen. An agent may fill the
// endpoint, the identity, the SSL settings and the schema filter. It may never
// fill the environment label, the colour, the password or the client key
// password (UIA-05): none of them is a field here, and the secret ones cannot
// be registered at all. The scope is Workspace only and the save mode never
// keeps a password for good (UIA-16).
func databaseUIScreen(db *DatabaseService, ssh *SSHConfigService) uiactions.Screen {
	return uiactions.Screen{
		ID: uiScreenDatabase, Title: "Database connection", Module: "database", ItemKind: "database_connection", NeedsVault: true,
		Fields: []uiactions.Field{
			{Name: uiFieldName, Type: uiactions.TypeText, MaxBytes: database.MaxNameRunes * 4, Validate: database.ValidateName},
			{Name: "engine", Type: uiactions.TypeEnum, Enum: []string{string(database.EnginePostgres), string(database.EngineMySQL)}},
			{Name: uiFieldHost, Type: uiactions.TypeText, MaxBytes: database.MaxHostBytes, Host: true, Validate: database.ValidateHost},
			{Name: uiFieldPort, Type: uiactions.TypeInt, Min: 1, Max: 65535},
			{Name: "database", Type: uiactions.TypeText, MaxBytes: database.MaxIdentBytes, Validate: database.ValidateDatabaseName},
			{Name: uiFieldUser, Type: uiactions.TypeText, MaxBytes: database.MaxIdentBytes, Validate: database.ValidateUser},
			{Name: uiFieldAuth, Type: uiactions.TypeEnum, Enum: []string{string(database.AuthUserPassword), string(database.AuthNone)}},
			{Name: uiFieldSSHConfig, Type: uiactions.TypeRef, MaxBytes: sshconn.MaxNameRunes * 4, Resolve: ssh.resolveUITunnel},
			{Name: uiFieldSSLMode, Type: uiactions.TypeEnum, Enum: []string{
				string(database.SSLDisable), string(database.SSLRequire), string(database.SSLVerifyCA), string(database.SSLVerifyFull),
			}},
			{Name: "ca_path", Type: uiactions.TypePath, MaxBytes: database.MaxPathBytes, Validate: database.ValidateFilePath},
			{Name: uiFieldCertPath, Type: uiactions.TypePath, MaxBytes: database.MaxPathBytes, Validate: database.ValidateFilePath},
			{Name: uiFieldKeyPath, Type: uiactions.TypePath, MaxBytes: database.MaxPathBytes, Validate: database.ValidateFilePath},
			{Name: "comment", Type: uiactions.TypeText, MaxBytes: database.MaxCommentRunes * 4, Validate: database.ValidateComment},
			{Name: "schema_filter", Type: uiactions.TypeText, MaxBytes: maxSchemaFilterBytes, Validate: database.ValidateSchemaFilterList},
			{Name: uiFieldSaveMode, Type: uiactions.TypeEnum, Enum: []string{string(database.SaveNever), string(database.SaveUntilRestart)}},
			{Name: uiFieldScope, Type: uiactions.TypeEnum, Enum: []string{uiScopeWorkspace}},
		},
		Item:           db.uiItem,
		DraftValidator: validateDatabaseDraft,
	}
}

// uiItem reads the saved connection the host validates a draft against. A
// connection of another workspace and a deleted one are the same answer. The
// snapshot carries no secret; the tunnel is its id, which only says whether
// there is one.
func (s *DatabaseService) uiItem(ctx context.Context, workspaceID, itemID string) (uiactions.Snapshot, error) {
	c, err := s.svc.Get(ctx, itemID, workspaceID)
	if errcode.CodeOf(err) == errcode.DatabaseNotFound {
		return nil, uiactions.ErrNotVisible
	}
	if err != nil {
		return nil, dbErr("read the database connection for a ui request", err)
	}
	return uiactions.Snapshot{
		uiFieldName: c.Name, "engine": string(c.Engine), uiFieldHost: c.Host, uiFieldPort: strconv.Itoa(c.Port), uiFieldUser: c.User, uiFieldAuth: string(c.Auth),
		uiFieldSSHConfig: c.SSHConfigID, uiFieldSSLMode: string(c.SSL.Mode), uiFieldCertPath: c.SSL.CertPath, uiFieldKeyPath: c.SSL.KeyPath,
	}, nil
}

// resolveUITunnel finds the SSH configuration by name in the workspace. A name
// that is not found, is not visible or names two configurations answers the
// same, as for the SSH screen's jump host. A configuration that has a jump of
// its own is fine here: the chain is the user's to build.
func (s *SSHConfigService) resolveUITunnel(ctx context.Context, workspaceID, name string) error {
	listing, err := s.svc.List(ctx, workspaceID)
	if err != nil {
		return sshErr("list ssh configurations for a ui request", err)
	}
	found := 0
	for i := range listing.Configs {
		if listing.Configs[i].Name == name {
			found++
		}
	}
	if found != 1 {
		return uiactions.ErrNotResolved
	}
	return nil
}

// validateDatabaseDraft holds the fields against each other and the saved
// connection. The SSL mode may not be below the default of the effective host:
// require for a host that is not loopback, and a connection that goes through
// an SSH configuration is never loopback. A draft that moves the host or adds a
// tunnel is checked against the mode that will stand, the saved one included.
// A host that is not known yet counts as not loopback.
func validateDatabaseDraft(draft map[string]string, saved uiactions.Snapshot) error {
	if err := checkDatabaseSSL(draft, saved); err != nil {
		return err
	}
	_, hasCert := draft[uiFieldCertPath]
	_, hasKey := draft[uiFieldKeyPath]
	if hasCert || hasKey {
		if (effective(draft, saved, uiFieldCertPath) == "") != (effective(draft, saved, uiFieldKeyPath) == "") {
			name := uiFieldCertPath
			if !hasCert {
				name = uiFieldKeyPath
			}
			return fmt.Errorf("%s without its pair: %w", name, uiactions.InvalidField(name))
		}
	}
	return nil
}

func checkDatabaseSSL(draft map[string]string, saved uiactions.Snapshot) error {
	_, hasMode := draft[uiFieldSSLMode]
	_, hasHost := draft[uiFieldHost]
	_, hasTunnel := draft[uiFieldSSHConfig]
	if !hasMode && !hasHost && !hasTunnel {
		return nil
	}
	mode := effective(draft, saved, uiFieldSSLMode)
	if mode != string(database.SSLDisable) {
		return nil
	}
	host := effective(draft, saved, uiFieldHost)
	tunneled := effective(draft, saved, uiFieldSSHConfig) != ""
	if tunneled || !database.IsLoopbackHost(host) {
		return fmt.Errorf("%s below the default of the host: %w", uiFieldSSLMode, uiactions.InvalidField(uiFieldSSLMode))
	}
	return nil
}

// effective is the value the form will hold: the draft's, else the saved one.
func effective(draft map[string]string, saved uiactions.Snapshot, name string) string {
	if v, ok := draft[name]; ok {
		return v
	}
	return saved[name]
}
