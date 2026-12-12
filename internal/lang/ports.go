package lang

import "context"

// Values of the workspace's consent to run language servers (FE-10).
const (
	ConsentAsk   = "ask"
	ConsentAllow = "allow"
	ConsentDeny  = "deny"
)

// State is the lifecycle state of the servers of one language in a workspace.
type State string

// The states ListLanguageServers reports.
const (
	StateStopped  State = "stopped"
	StateStarting State = "starting"
	StateReady    State = "ready"
	StateFailed   State = "failed"
)

// Document is a file inside a registered root, resolved by the workspace:
// Abs is canonical and RootDir is the canonical root directory.
type Document struct {
	RootName string
	RootDir  string
	Abs      string
}

// Place is where a location returned by a server lies, as the workspace judged
// it. Inside is true for a file in a registered root (RootName and Path name
// it); otherwise only Abs is set and the file opens read-only.
type Place struct {
	Inside   bool
	RootName string
	Path     string
	Abs      string
}

// Workspaces is what the package needs of the workspace domain. It is a port:
// the path rules and the stored consent belong to the workspace.
type Workspaces interface {
	// LanguageConsent returns ConsentAsk, ConsentAllow or ConsentDeny.
	LanguageConsent(ctx context.Context, workspaceID string) (string, error)
	SetLanguageConsent(ctx context.Context, workspaceID string, allowed bool) error
	// ResolveDocument confines a root-relative path to the named root with the
	// rules of a read and refuses protected paths.
	ResolveDocument(ctx context.Context, workspaceID, rootName, path string) (Document, error)
	// ClassifyLocation judges an absolute path a server returned: inside a root
	// it applies the root's rules, outside it accepts only a regular text file
	// that the block list does not protect.
	ClassifyLocation(ctx context.Context, workspaceID, abs string) (Place, error)
}

// DocRef names a document of a workspace root.
type DocRef struct {
	WorkspaceID string
	RootName    string
	Path        string
}

// Location is one definition the app may open. Line and Character are the
// zero-based LSP position (UTF-16 code units, as the editor counts).
type Location struct {
	Inside    bool
	RootName  string
	Path      string
	Abs       string
	Line      int
	Character int
}

// ServerInfo is one row of ListLanguageServers.
type ServerInfo struct {
	Language  string
	Command   string
	Installed bool
	State     State
	Consent   string
}
