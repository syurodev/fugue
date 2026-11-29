package appwin

import (
	"errors"
	"strings"

	"github.com/syurodev/fugue/pkg/client"
)

// hostErrorMessage maps Host API error codes onto user-facing messages while
// never echoing entry or secret content.
func hostErrorMessage(err error) string {
	if err == nil {
		return ""
	}
	if errors.Is(err, client.ErrDisconnected) {
		return "Disconnected from the Fugue host. Reconnect and try again."
	}
	if errors.Is(err, client.ErrMemoryImportFileTooLarge) {
		return "Import file exceeds the 32 MiB limit."
	}
	if capacity, ok := client.VendorCapacityOf(err); ok {
		return capacityMessage(capacity)
	}
	if code, ok := client.VendorCodeOf(err); ok && code != "" {
		return vendorErrorMessage(code, stripCodePrefix(err.Error(), code))
	}
	if mapped, ok := workspaceOrMemoryError(err); ok {
		return mapped
	}
	return err.Error()
}

func workspaceOrMemoryError(err error) (string, bool) {
	if code, ok := client.MemoryCodeOf(err); ok && code != "" {
		if msg := memoryErrorMessage(code); msg != "" {
			return msg, true
		}
	}
	// A rename refused before posting (the read's hash no longer matches the
	// chain's) carries the same typed stale answer as the host's refused
	// compare-and-swap, without the connect detail; both map alike.
	if errors.Is(err, client.ErrWorkspaceConfigChanged) {
		return "The workspace changed on disk. Reload and try again.", true
	}
	if code, ok := client.WorkspaceCodeOf(err); ok && code != "" {
		stripped := stripCodePrefix(err.Error(), code)
		if mapped := workspaceErrorMessage(code, stripped); mapped != "" {
			return mapped, true
		}
		return stripped, true
	}
	return "", false
}

func stripCodePrefix(msg, code string) string {
	if _, after, found := strings.Cut(msg, code+": "); found {
		return strings.TrimSpace(after)
	}
	return msg
}

func memoryErrorMessage(code string) string {
	switch code {
	case client.MemoryCodeRevisionConflict:
		return "This entry changed — reloaded the latest version."
	case client.MemoryCodeContainsSecret:
		return "Rejected: entry appears to contain a secret."
	case client.MemoryCodeLabelTaken:
		return "That label is already used by another valid entry in this workspace."
	case client.MemoryCodeTooLarge:
		return "Entry exceeds the allowed size or keyword count limit."
	case client.MemoryCodeLanguage:
		return "Write the entry mainly in English."
	case client.MemoryCodeRateLimited:
		return "Memory write rate limit exceeded. Wait a moment and try again."
	case client.MemoryCodeLimitReached:
		return "Workspace memory has reached its maximum number of valid entries."
	case client.MemoryCodeImportInvalid:
		return "The selected file is not a valid Fugue memory Markdown export."
	case client.MemoryCodeImportStale:
		return "Memory changed since this preview. Preview the file again."
	default:
		return ""
	}
}

func workspaceErrorMessage(code, stripped string) string {
	switch code {
	case "workspace.root_invalid":
		return workspaceRootInvalidMessage(stripped)
	case "workspace.path_denied":
		return workspacePathDeniedMessage(stripped)
	case "workspace.root_missing":
		return "This folder does not exist on disk."
	case "workspace.already_exists":
		return "A workspace with this ID already exists."
	case "workspace.ownership_invalid":
		return "Cannot access this folder with the current user permissions."
	case "workspace.id_invalid":
		return "The workspace identifier is not valid."
	case client.WorkspaceCodeConfigInvalid:
		return "The workspace configuration is not valid."
	case client.WorkspaceCodeConfigChanged:
		return "The workspace changed on disk. Reload and try again."
	default:
		return ""
	}
}

func workspaceRootInvalidMessage(stripped string) string {
	switch {
	case strings.Contains(stripped, "inside another root"), strings.Contains(stripped, "overlaps with"):
		return "This folder is inside another folder of this workspace."
	case strings.Contains(stripped, "duplicate root name"):
		return "Another folder already uses this name."
	case strings.Contains(stripped, "duplicate root path"):
		return "This folder is already added to this workspace."
	case strings.Contains(stripped, "must be absolute"):
		return "Folder path must be an absolute path."
	case strings.Contains(stripped, "not a directory"):
		return "Selected path is not a folder."
	case strings.Contains(stripped, "invalid root name"):
		return "Folder names may use only lowercase letters, numbers, and hyphens."
	case strings.Contains(stripped, "invalid root access"):
		return "Folder access must be read-write or read-only."
	case strings.Contains(stripped, "workspace name cannot be empty"):
		return "Workspace name cannot be empty."
	default:
		return stripped
	}
}

func workspacePathDeniedMessage(stripped string) string {
	switch {
	case strings.Contains(stripped, "filesystem root"):
		return "The filesystem root cannot be added as a workspace folder."
	case strings.Contains(stripped, "Fugue home"):
		return "Folders inside the Fugue home directory cannot be added."
	case strings.Contains(stripped, "data directory"):
		return "Folders inside the Fugue data directory cannot be added."
	default:
		return "This folder path is not allowed."
	}
}

func vendorErrorMessage(code, stripped string) string {
	switch code {
	case "vendor.vault_locked":
		return "The vault is locked. Unlock the vault to start a session."
	case "vendor.invalid_profile":
		return "The chosen model or effort is not valid for this vendor."
	case "vendor.unsupported":
		return "This vendor is unavailable or not installed."
	case "vendor.workspace_mismatch":
		return "The selected workspace or root is not valid."
	default:
		return stripped
	}
}
