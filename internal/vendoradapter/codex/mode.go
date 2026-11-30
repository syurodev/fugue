package codex

import (
	"context"
	"encoding/json"
	"fmt"
	"slices"

	"github.com/syurodev/fugue/internal/vendor"
)

// The permission mode of a Codex session (vendor-runtime §7): an approval
// policy plus a sandbox level, named "<approval policy>/<sandbox>" in the
// protocol's own words. The host allowlist mirrors Codex's own built-in
// approval presets: Read Only and Default (read and edit in the workspace, ask
// for the rest). The third preset, Full Access, is danger-full-access with no
// approval; it and the never-ask policy are on the §8 denylist and are never
// listed, whatever Codex itself offers.
const (
	sandboxWorkspaceWrite = "workspace-write"
	policyWorkspaceWrite  = "workspaceWrite"
)

type modeSpec struct {
	id, label, approval, sandbox, sandboxType string
}

func permissionModes() []modeSpec {
	return []modeSpec{
		{id: "on-request/read-only", label: "Read Only", approval: "on-request", sandbox: "read-only", sandboxType: "readOnly"},
		{id: "on-request/workspace-write", label: "Default", approval: "on-request", sandbox: sandboxWorkspaceWrite, sandboxType: policyWorkspaceWrite},
	}
}

func modeCapability() vendor.ModeCapability {
	modes := permissionModes()
	ids := make([]string, 0, len(modes))
	for i := range modes {
		ids = append(ids, modes[i].id)
	}
	info := make([]vendor.ModeInfo, 0, len(modes))
	for i := range modes {
		info = append(info, vendor.ModeInfo{ID: modes[i].id, Label: modes[i].label})
	}
	return vendor.ModeCapability{Modes: ids, Info: info, Switch: vendor.ModeSwitchNextTurn}
}

func validateMode(mode string) error {
	if err := vendor.ValidateMode(modeCapability(), mode); err != nil {
		return fmt.Errorf("codex permission mode: %w", err)
	}
	return nil
}

func lookupMode(mode string) (modeSpec, bool) {
	modes := permissionModes()
	i := slices.IndexFunc(modes, func(m modeSpec) bool { return m.id == mode })
	if i < 0 {
		return modeSpec{}, false
	}
	return modes[i], true
}

// modePolicy returns the approval policy and the sandbox mode (thread/start
// spelling) of an allowlisted mode, and empty values for any other.
func modePolicy(mode string) (approval, sandbox string) {
	m, ok := lookupMode(mode)
	if !ok {
		return "", ""
	}
	return m.approval, m.sandbox
}

// sandboxPolicyType maps a sandbox mode to the policy type of turn/start.
func sandboxPolicyType(sandbox string) string {
	modes := permissionModes()
	i := slices.IndexFunc(modes, func(m modeSpec) bool { return m.sandbox == sandbox })
	if i < 0 {
		return ""
	}
	return modes[i].sandboxType
}

// approvalName reads the approval policy of a response: its string form, or
// "granular" for the object form.
func approvalName(raw json.RawMessage) string {
	var name string
	if json.Unmarshal(raw, &name) == nil {
		return name
	}
	if len(raw) > 0 && raw[0] == '{' {
		return "granular"
	}
	return ""
}

// sandboxName maps the sandbox policy type of a response to the sandbox mode
// spelling. A type the adapter does not know reads as empty.
func sandboxName(policyType string) string {
	switch policyType {
	case "readOnly":
		return "read-only"
	case policyWorkspaceWrite:
		return sandboxWorkspaceWrite
	case "dangerFullAccess":
		return "danger-full-access"
	case "externalSandbox":
		return "external-sandbox"
	default:
		return ""
	}
}

// modeFromPolicy names the mode a response reports. It is a report, not a
// choice: a policy the user configured outside Fugue shows as it is, even when
// it is not on the allowlist, and is never offered to switch to.
func modeFromPolicy(approval json.RawMessage, sandboxType string) string {
	name, sandbox := approvalName(approval), sandboxName(sandboxType)
	if name == "" || sandbox == "" || !safeModeWord(name) {
		return ""
	}
	return name + "/" + sandbox
}

func safeModeWord(s string) bool {
	for i := range len(s) {
		if c := s[i]; (c < 'a' || c > 'z') && c != '-' {
			return false
		}
	}
	return s != ""
}

var (
	_ vendor.ModeSwitcher = (*Session)(nil)
	_ vendor.ModeReporter = (*Session)(nil)
)

// PermissionMode returns the mode the vendor reports as in effect.
func (s *Session) PermissionMode() string {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.mode
}

// SetPermissionMode stages mode for the next turn/start: Codex has no request
// that changes a thread's policy on its own, only the per-turn override. The
// mode counts once Codex accepts that turn, so the result is not Applied and
// carries the mode still in effect.
func (s *Session) SetPermissionMode(_ context.Context, mode string) (vendor.ModeResult, error) {
	if mode == "" {
		return vendor.ModeResult{}, vendor.ErrInvalidMode
	}
	if err := validateMode(mode); err != nil {
		return vendor.ModeResult{}, err
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.state == stateClosed {
		return vendor.ModeResult{}, s.closedErrLocked()
	}
	if mode == s.mode {
		s.pendingMode = ""
		return vendor.ModeResult{Mode: s.mode, Applied: true}, nil
	}
	s.pendingMode = mode
	return vendor.ModeResult{Mode: s.mode}, nil
}

// commitStagedMode records the staged mode after Codex accepted the turn that
// carried it, and tells the host.
func (s *Session) commitStagedMode(staged string) {
	if staged == "" {
		return
	}
	s.mu.Lock()
	if s.pendingMode != staged {
		s.mu.Unlock()
		return
	}
	s.mode, s.pendingMode = staged, ""
	s.mu.Unlock()
	select {
	case s.obsCh <- Observation{PermissionMode: staged}:
	default:
	}
}

type (
	// ThreadStartResponse is the response payload for thread/start and thread/resume.
	ThreadStartResponse struct {
		Thread Thread `json:"thread"`
		Model  string `json:"model"`
		// ApprovalPolicy is a string, or an object for the granular policy.
		ApprovalPolicy  json.RawMessage `json:"approvalPolicy"`
		Sandbox         SandboxPolicy   `json:"sandbox"`
		ReasoningEffort *string         `json:"reasoningEffort"`
	}
	// SandboxPolicy is the sandbox policy in effect; only its type is read.
	SandboxPolicy struct {
		Type string `json:"type"`
	}
)

// requireNative refuses attachments this vendor cannot take natively.
func requireNative(atts []vendor.Attachment) error {
	capab := Capability()
	if err := vendor.RequireNative(atts, &capab); err != nil {
		return fmt.Errorf("check attachments: %w", err)
	}
	return nil
}
