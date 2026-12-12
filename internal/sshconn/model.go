package sshconn

import (
	"time"

	"github.com/syurodev/fugue/internal/platform/redact"
)

// Auth is how a configuration authenticates (SSH-02).
type Auth string

// The authentication kinds.
const (
	AuthKeyFile  Auth = "KEY_FILE"
	AuthAgent    Auth = "AGENT"
	AuthPassword Auth = "PASSWORD"
)

// SaveMode decides where a passphrase or password is kept (SSH-03).
type SaveMode string

// The save modes.
const (
	SaveForever      SaveMode = "FOREVER"
	SaveUntilRestart SaveMode = "UNTIL_RESTART"
	SaveNever        SaveMode = "NEVER"
)

// ScopeKind is where a configuration is visible.
type ScopeKind string

// The scope kinds. The values are the scope_kind column.
const (
	ScopeGlobal    ScopeKind = "global"
	ScopeWorkspace ScopeKind = "workspace"
)

// Limits from ssh.mdx §13 and §3.
const (
	// DefaultPort is the SSH port used when a configuration leaves it empty.
	DefaultPort = 22
	// MaxNameRunes is the longest configuration name.
	MaxNameRunes = 100
	// MaxHostBytes is the longest host name (the DNS limit).
	MaxHostBytes = 253
	// MaxUserBytes is the longest user name.
	MaxUserBytes = 128
	// MaxKeyPathBytes is the longest key path.
	MaxKeyPathBytes = 4096
	// MaxSecretBytes is the largest passphrase or password.
	MaxSecretBytes = 4096
	// MaxConfigs is the most configurations per scope.
	MaxConfigs = 512
	// MaxScopeIDBytes is the longest workspace id.
	MaxScopeIDBytes = 128
	// MaxTrustedHostKeys is the most fingerprints kept per configuration.
	MaxTrustedHostKeys = 64
)

// Scope is Global, or a Workspace with its id.
type Scope struct {
	Kind        ScopeKind
	WorkspaceID string
}

// Config is one SSH configuration. It carries no secret: HasSecret is the only
// thing it says about one. KeyPath is the path as typed, never file content.
type Config struct {
	ID              string
	Name            string
	Host            string
	Port            int
	User            string
	Auth            Auth
	KeyPath         string
	SaveMode        SaveMode
	ProxyJumpID     string
	TrustedHostKeys []string
	Scope           Scope
	HasSecret       bool
	CreatedAt       time.Time
	UpdatedAt       time.Time
}

// Summary is what List returns while the vault is locked: id, name and scope.
type Summary struct {
	ID    string
	Name  string
	Scope Scope
}

// Listing is the result of List. While the vault is locked only Summary fields
// of each Config are filled and DetailsWithheld is true.
type Listing struct {
	Configs         []Config
	DetailsWithheld bool
}

// User is a thing that uses a configuration.
type User struct {
	Kind string
	ID   string
	Name string
}

// UserKindSSHConfig is the User kind of a configuration that names another as
// its jump.
const UserKindSSHConfig = "ssh_config"

// SaveInput is a Save request. Config.ID empty creates. Secret is the optional
// passphrase or password; ClearSecret removes a stored one.
type SaveInput struct {
	Config      Config
	Secret      redact.Secret
	ClearSecret bool
}

// DeleteResult is the outcome of Delete. Users is filled when the
// configuration is in use and Deleted is false because it was not confirmed.
type DeleteResult struct {
	Deleted bool
	Users   []User
}
