package database

import (
	"time"

	"github.com/syurodev/fugue/internal/environments"
	"github.com/syurodev/fugue/internal/platform/redact"
)

// Engine is the database engine of a connection (DB-02). MariaDB uses EngineMySQL.
type Engine string

// The engines.
const (
	EnginePostgres Engine = "postgres"
	EngineMySQL    Engine = "mysql"
)

// Auth is how a connection authenticates.
type Auth string

// The authentication kinds.
const (
	AuthUserPassword Auth = "user_password"
	AuthNone         Auth = "none"
)

// SaveMode decides where a password is kept (DB-09, SSH-03).
type SaveMode string

// The save modes.
const (
	SaveForever      SaveMode = "FOREVER"
	SaveUntilRestart SaveMode = "UNTIL_RESTART"
	SaveNever        SaveMode = "NEVER"
)

// SSLMode is the SSL mode of a connection (database.mdx §3).
type SSLMode string

// The SSL modes. The empty mode on save means the default for the host.
const (
	SSLDisable    SSLMode = "disable"
	SSLRequire    SSLMode = "require"
	SSLVerifyCA   SSLMode = "verify-ca"
	SSLVerifyFull SSLMode = "verify-full"
)

// ScopeKind is where a connection is visible (DB-19).
type ScopeKind string

// The scope kinds. The values are the scope_kind column.
const (
	ScopeGlobal    ScopeKind = "global"
	ScopeWorkspace ScopeKind = "workspace"
)

// Scope is Global, or a Workspace with its id.
type Scope struct {
	Kind        ScopeKind
	WorkspaceID string
}

// Limits of a connection record and of what the host reads for it.
const (
	// MaxNameRunes is the longest connection name.
	MaxNameRunes = 100
	// MaxHostBytes is the longest host name (the DNS limit).
	MaxHostBytes = 253
	// MaxIdentBytes is the longest user or database name.
	MaxIdentBytes = 128
	// MaxPathBytes is the longest certificate or key path.
	MaxPathBytes = 4096
	// MaxLabelRunes is the longest environment label.
	MaxLabelRunes = 32
	// MaxCommentRunes is the longest comment.
	MaxCommentRunes = 1000
	// MaxFilterEntries is the most schema filter entries.
	MaxFilterEntries = 64
	// MaxSensitiveEntries is the most sensitive column patterns.
	MaxSensitiveEntries = 256
	// MaxPatternBytes is the longest schema filter entry or column pattern.
	MaxPatternBytes = 512
	// MaxSecretBytes is the largest password or key password.
	MaxSecretBytes = 4096
	// MaxConnections is the most connections per scope.
	MaxConnections = 512
	// MaxScopeIDBytes is the longest workspace id.
	MaxScopeIDBytes = 128
	// MaxURLBytes is the longest connection URL ParseURL reads (8 KiB).
	MaxURLBytes = 8 * 1024
	// MaxFileBytes is the largest certificate or key file (1 MiB).
	MaxFileBytes = 1 << 20
)

// SSL holds the SSL settings. The paths are as typed; file content is read at
// each connect and never kept.
type SSL struct {
	Mode     SSLMode
	CAPath   string
	CertPath string
	KeyPath  string
}

// Connection is one stored connection. It carries no secret: HasPassword and
// HasKeyPassword are the only things it says about one.
type Connection struct {
	ID                   string
	Name                 string
	Engine               Engine
	Host                 string
	Port                 int
	Database             string
	User                 string
	Auth                 Auth
	SaveMode             SaveMode
	SSHConfigID          string
	SSL                  SSL
	EnvLabel             string
	Color                string
	Comment              string
	SchemaFilter         []string
	SensitiveColumns     []string
	WarnBeforeProdWrites bool
	Scope                Scope
	HasPassword          bool
	HasKeyPassword       bool
	CreatedAt            time.Time
	UpdatedAt            time.Time
}

// Listing is the result of List. While the vault is locked only ID, Name and
// Scope of each Connection are filled and DetailsWithheld is true.
type Listing struct {
	Connections     []Connection
	DetailsWithheld bool
}

// User is a thing that uses an SSH configuration, for the SSH delete check.
type User struct {
	Kind string
	ID   string
	Name string
}

// UserKindDatabase is the User kind of a connection that tunnels through an
// SSH configuration.
const UserKindDatabase = "database_connection"

// Secrets are the secrets that travel with a Save or a test: the database
// password and the password of the client key file.
type Secrets struct {
	Password    redact.Secret
	KeyPassword redact.Secret
}

// SaveInput is a Save request. Config.ID empty creates. PendingID names a
// password ParseURL kept in memory; it is used only when Password is empty.
type SaveInput struct {
	Config           Connection
	Secrets          Secrets
	ClearPassword    bool
	ClearKeyPassword bool
	PendingID        string
}

// ProdLike reports whether the connection gets the prod treatment: every label
// other than dev, uat and stg, custom labels included (DB-06). Fail closed.
func (c *Connection) ProdLike() bool {
	switch c.EnvLabel {
	case environments.TagDev, environments.TagUat, environments.TagStg:
		return false
	default:
		return true
	}
}
