package appwin

import (
	"errors"
	"fmt"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/pkg/client"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
)

var errHostScripted = errors.New("scripted error")

type codedMsgErr string

func (e codedMsgErr) Error() string { return string(e) }

func scriptedCodedErr(t *testing.T, code, rawMsg string) error {
	t.Helper()
	cerr := connect.NewError(connect.CodeFailedPrecondition, codedMsgErr(code+": "+rawMsg))
	detail, err := connect.NewErrorDetail(&hostv1.ErrorDetail{Code: code})
	if err != nil {
		t.Fatalf("NewErrorDetail: %v", err)
	}
	cerr.AddDetail(detail)
	return fmt.Errorf("the operation failed: %w", cerr)
}

func TestHostErrorMessageTable(t *testing.T) {
	t.Parallel()
	if got := hostErrorMessage(nil); got != "" {
		t.Fatalf("hostErrorMessage(nil) = %q, want empty", got)
	}
	cases := []struct {
		name string
		err  error
		want string
	}{
		{"disconnected", client.ErrDisconnected, "Disconnected from the Fugue host. Reconnect and try again."},
		{"import-too-large", client.ErrMemoryImportFileTooLarge, "Import file exceeds the 32 MiB limit."},
		// The rename's own stale compare-and-swap carries the typed answer
		// without the connect detail; it maps like the host's coded refusal.
		{"stale-rename", fmt.Errorf("the workspace change failed: %w", client.ErrWorkspaceConfigChanged), "The workspace changed on disk. Reload and try again."},
		{"mem-conflict", scriptedCodedErr(t, client.MemoryCodeRevisionConflict, "stale rev"), "This entry changed — reloaded the latest version."},
		{"mem-secret", scriptedCodedErr(t, client.MemoryCodeContainsSecret, "key=xyz"), "Rejected: entry appears to contain a secret."},
		{"mem-label-taken", scriptedCodedErr(t, client.MemoryCodeLabelTaken, "dup"), "That label is already used by another valid entry in this workspace."},
		{"mem-too-large", scriptedCodedErr(t, client.MemoryCodeTooLarge, "8KiB"), "Entry exceeds the allowed size or keyword count limit."},
		{"mem-language", scriptedCodedErr(t, client.MemoryCodeLanguage, "non-en"), "Write the entry mainly in English."},
		{"mem-rate-limited", scriptedCodedErr(t, client.MemoryCodeRateLimited, "rate"), "Memory write rate limit exceeded. Wait a moment and try again."},
		{"mem-limit-reached", scriptedCodedErr(t, client.MemoryCodeLimitReached, "cap"), "Workspace memory has reached its maximum number of valid entries."},
		{"mem-import-invalid", scriptedCodedErr(t, client.MemoryCodeImportInvalid, "bad"), "The selected file is not a valid Fugue memory Markdown export."},
		{"mem-import-stale", scriptedCodedErr(t, client.MemoryCodeImportStale, "stale"), "Memory changed since this preview. Preview the file again."},
		{"ws-root-inside", scriptedCodedErr(t, "workspace.root_invalid", "the path sits inside another root"), "This folder is inside another folder of this workspace."},
		{"ws-root-overlap", scriptedCodedErr(t, "workspace.root_invalid", "root /a/b overlaps with existing root /a"), "This folder is inside another folder of this workspace."},
		{"ws-dup-name", scriptedCodedErr(t, "workspace.root_invalid", `duplicate root name "app"`), "Another folder already uses this name."},
		{"ws-dup-path", scriptedCodedErr(t, "workspace.root_invalid", "duplicate root path /a"), "This folder is already added to this workspace."},
		{"ws-not-abs", scriptedCodedErr(t, "workspace.root_invalid", "root path must be absolute: rel"), "Folder path must be an absolute path."},
		{"ws-not-dir", scriptedCodedErr(t, "workspace.root_invalid", "root path is not a directory: /f"), "Selected path is not a folder."},
		{"ws-bad-name", scriptedCodedErr(t, "workspace.root_invalid", "invalid root name \"Bad\""), "Folder names may use only lowercase letters, numbers, and hyphens."},
		{"ws-bad-access", scriptedCodedErr(t, "workspace.root_invalid", "invalid root access \"x\""), "Folder access must be read-write or read-only."},
		{"ws-empty-name", scriptedCodedErr(t, "workspace.root_invalid", "workspace name cannot be empty"), "Workspace name cannot be empty."},
		{"ws-root-invalid-other", scriptedCodedErr(t, "workspace.root_invalid", "other root issue"), "other root issue"},
		{"ws-path-denied-root", scriptedCodedErr(t, "workspace.path_denied", "root cannot be the filesystem root '/'"), "The filesystem root cannot be added as a workspace folder."},
		{"ws-path-denied-home", scriptedCodedErr(t, "workspace.path_denied", "root path /x is inside Fugue home /y"), "Folders inside the Fugue home directory cannot be added."},
		{"ws-path-denied-data", scriptedCodedErr(t, "workspace.path_denied", "root path /x is inside data directory /y"), "Folders inside the Fugue data directory cannot be added."},
		{"ws-path-denied-other", scriptedCodedErr(t, "workspace.path_denied", "denied"), "This folder path is not allowed."},
		{"ws-root-missing", scriptedCodedErr(t, "workspace.root_missing", "missing"), "This folder does not exist on disk."},
		{"ws-already-exists", scriptedCodedErr(t, "workspace.already_exists", "exists"), "A workspace with this ID already exists."},
		{"ws-ownership", scriptedCodedErr(t, "workspace.ownership_invalid", "owner"), "Cannot access this folder with the current user permissions."},
		{"ws-id-invalid", scriptedCodedErr(t, "workspace.id_invalid", "bad id"), "The workspace identifier is not valid."},
		{"ws-config-invalid", scriptedCodedErr(t, client.WorkspaceCodeConfigInvalid, "bad"), "The workspace configuration is not valid."},
		{"ws-config-changed", scriptedCodedErr(t, client.WorkspaceCodeConfigChanged, "changed"), "The workspace changed on disk. Reload and try again."},
		{"ws-unknown-stripped", scriptedCodedErr(t, "workspace.delete_failed", "busy files remain"), "busy files remain"},
		{"plain-fallback", errHostScripted, "scripted error"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			if got := hostErrorMessage(tc.err); got != tc.want {
				t.Fatalf("hostErrorMessage = %q, want %q", got, tc.want)
			}
		})
	}
}
