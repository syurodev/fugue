package apiclient

import (
	"context"
	"io"
	"net"
	"time"

	"github.com/syurodev/fugue/internal/platform/redact"
)

// FileStamp identifies a specific version of a file on disk for conditional
// writes (stamp checks).
type FileStamp struct {
	Version string
	Size    int64
	MtimeNS int64
}

// FileRead is the result of reading a single confined file under .fugue/api/.
type FileRead struct {
	Content   string
	Stamp     FileStamp
	Truncated bool
}

// TreeIssue describes a symlink or unreadable entry skipped while listing
// .fugue/api/.
type TreeIssue struct {
	Path   string
	Reason string
}

// TreeListing is the result of walking .fugue/api/.
type TreeListing struct {
	Files  []string
	Issues []TreeIssue
}

// FilePort confines all collection and environment file operations to the
// host's workspace file rules and conditional write layer.
type FilePort interface {
	ReadAPIFile(ctx context.Context, workspaceID, rootName, relPath string) (*FileRead, error)
	ListAPITree(ctx context.Context, workspaceID, rootName string, maxEntries int) (TreeListing, error)
	WriteAPIFile(ctx context.Context, workspaceID, rootName, relPath, baseVersion, content string) (FileStamp, error)
	DeleteAPIFile(ctx context.Context, workspaceID, rootName, relPath, baseVersion string) error
	MoveAPIFile(ctx context.Context, workspaceID, rootName, fromRelPath, toRelPath, baseVersion string) (FileStamp, error)
}

// SecretPort opens secret values inside the host only when building the send
// view. It must return errcode.APIClientVaultLocked when the vault is locked
// and errcode.APIClientSecretNotFound when the referenced secret does not exist.
type SecretPort interface {
	OpenSecret(ctx context.Context, workspaceID, scope, ref string) (redact.Secret, error)
}

// ActiveEnvPort persists the active environment name per workspace in app
// state, never inside workspace files.
type ActiveEnvPort interface {
	GetActiveEnvironment(ctx context.Context, workspaceID string) (string, error)
	SetActiveEnvironment(ctx context.Context, workspaceID, envName string) error
	ClearActiveEnvironmentIf(ctx context.Context, workspaceID, expected string) error
}

// WorkspaceFilePort opens regular files inside a workspace root for HTTP file
// and multipart request bodies. Symlinks leaving the workspace, directories,
// FIFOs and devices must be refused.
type WorkspaceFilePort interface {
	OpenWorkspaceFile(ctx context.Context, workspaceID, rootName, relPath string, maxBytes int64) (io.ReadCloser, int64, error)
}

// SecretBinding identifies one approved (workspace, root, environment, variable,
// secret_ref, secret_scope) binding (api-client.mdx AC-21).
type SecretBinding struct {
	WorkspaceID     string
	RootName        string
	EnvironmentName string
	VariableName    string
	SecretRef       string
	SecretScope     string
	ApprovedAt      time.Time
}

// SecretBindingPort stores and checks user approvals for secret variable
// bindings in app state (api-client.mdx AC-21).
type SecretBindingPort interface {
	ListSecretBindings(ctx context.Context, workspaceID, rootName, envName string) ([]SecretBinding, error)
	ApproveSecretBinding(ctx context.Context, binding *SecretBinding) error
	IsSecretBindingApproved(ctx context.Context, workspaceID, rootName, envName, varName, secretRef, secretScope string) (bool, error)
}

// HostResolver resolves host names to IP addresses for egress verification and
// IP pinning (api-client.mdx §3, §13). Tests inject a fake resolver to test
// metadata addresses and DNS rebinding deterministically.
type HostResolver interface {
	LookupIPAddr(ctx context.Context, host string) ([]net.IPAddr, error)
}
