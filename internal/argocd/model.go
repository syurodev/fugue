package argocd

import (
	"time"

	"github.com/syurodev/fugue/internal/platform/redact"
)

// Limits of the profile model (argocd.mdx §5.1, §12).
const (
	// MaxProfiles is the number of profiles the host keeps.
	MaxProfiles = 50
	// MaxNameRunes bounds a profile name.
	MaxNameRunes = 100
	// MaxGroupRunes bounds a display group.
	MaxGroupRunes = 40
	// MaxLabelRunes bounds an environment label.
	MaxLabelRunes = 40
	// MaxUsernameRunes bounds a username.
	MaxUsernameRunes = 200
	// MaxDefaultProjects bounds the default project filter.
	MaxDefaultProjects = 50
	// MaxProjectRunes bounds one project name.
	MaxProjectRunes = 100
	// MaxSecretBytes bounds a password or an API token.
	MaxSecretBytes = 8192
)

// AuthMode is how a profile authenticates to its ArgoCD server (ARGO-05).
type AuthMode string

const (
	// AuthLocal logs in with a username and password (POST /api/v1/session).
	AuthLocal AuthMode = "local"
	// AuthAPIToken sends a pre-issued API token as a bearer token.
	AuthAPIToken AuthMode = "api_token"
	// AuthSSOBrowser is reserved; Save refuses it until the SSO issues land.
	AuthSSOBrowser AuthMode = "sso_browser"
)

// SaveMode says where a password or token is kept (ARGO-03).
type SaveMode string

const (
	// SaveForever keeps the secret in the secret store.
	SaveForever SaveMode = "FOREVER"
	// SaveUntilRestart keeps it in RAM until the vault locks or the host exits.
	SaveUntilRestart SaveMode = "UNTIL_RESTART"
	// SaveNever keeps nothing; ProvideSecret supplies it for each connection.
	SaveNever SaveMode = "NEVER"
)

// AgentAccess is what agent tools may do with a profile (ARGO-18).
type AgentAccess string

const (
	// AgentNone hides the profile from agents.
	AgentNone AgentAccess = "none"
	// AgentRead lets agents read; it is the default.
	AgentRead AgentAccess = "read"
	// AgentWrite lets agents act after approval; only dev, uat and stg allow it.
	AgentWrite AgentAccess = "write"
)

// ScopeKind is global or workspace.
type ScopeKind string

const (
	// ScopeGlobal is visible in every workspace.
	ScopeGlobal ScopeKind = "global"
	// ScopeWorkspace is visible only in its own workspace.
	ScopeWorkspace ScopeKind = "workspace"
)

// Scope is Global, or a Workspace with its id.
type Scope struct {
	Kind        ScopeKind
	WorkspaceID string
}

// Profile is one ArgoCD server connection. It never carries a secret: HasSecret
// is the only thing it says about one.
type Profile struct {
	ID              string
	Name            string
	BaseURL         string
	AuthMode        AuthMode
	EnvLabel        string
	Group           string
	Username        string
	SaveMode        SaveMode
	TLSInsecure     bool
	AgentAccess     AgentAccess
	DefaultProjects []string
	Scope           Scope
	HasSecret       bool
	CreatedAt       time.Time
	UpdatedAt       time.Time
}

// SaveInput is a Save request. Secret is the password or API token; empty keeps
// the stored one, ClearSecret removes it.
type SaveInput struct {
	Profile     Profile
	Secret      redact.Secret
	ClearSecret bool
}

// Listing is the result of List. While the vault is locked DetailsWithheld is
// true and each profile carries only id, name, env_label, group and scope.
type Listing struct {
	Profiles        []Profile
	DetailsWithheld bool
}

// State is the state of a profile's session (§5.2).
type State string

const (
	// StateDisconnected has no live session.
	StateDisconnected State = "disconnected"
	// StateAuthenticating is logging in.
	StateAuthenticating State = "authenticating"
	// StateConnected holds a token.
	StateConnected State = "connected"
	// StateRefreshing is logging in again after a 401.
	StateRefreshing State = "refreshing"
	// StateAuthRequired needs the user; AuthStatus.Reason says what.
	StateAuthRequired State = "auth_required"
	// StateError failed for a reason that is not about credentials.
	StateError State = "error"
)

// Reason says why a session is in auth_required.
type Reason string

const (
	// ReasonNone is the empty reason.
	ReasonNone Reason = ""
	// ReasonLoginNeeded means the profile never connected.
	ReasonLoginNeeded Reason = "login_needed"
	// ReasonSessionExpired means the server rejected the token.
	ReasonSessionExpired Reason = "session_expired"
	// ReasonSecretNeeded means a NEVER profile needs ProvideSecret and Connect.
	ReasonSecretNeeded Reason = "secret_needed"
	// ReasonTooManyFailures means three logins in a row failed; only an explicit
	// Connect starts again.
	ReasonTooManyFailures Reason = "too_many_failures"
)

// AuthStatus is the session state of one profile. ErrorCode is a stable code,
// never a message from the server.
type AuthStatus struct {
	State     State
	Reason    Reason
	ExpiresAt time.Time
	ErrorCode string
}

// ProbeResult is what ProbeServer learned from the public endpoints.
type ProbeResult struct {
	Version string
	// SSO is true when the server has an OIDC or Dex login configured.
	SSO bool
	// Local is true unless the server disables local logins.
	Local bool
}
