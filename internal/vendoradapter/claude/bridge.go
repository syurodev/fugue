package claude

// The Fugue bridge as the Claude CLI sees it (VR-04): the inline MCP
// configuration, the exact-name allow list of its opted-in tools, and the stdio prompt
// value that routes every other permission ask to the host (FUG-232).

import (
	"encoding/json"
	"path/filepath"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

const permissionPromptStdio = "stdio"

// maxBridgeToolNameLength bounds one pre-approved tool name.
const maxBridgeToolNameLength = 64

func isBridgeToolNameChar(c byte) bool {
	return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_'
}

// bridgeAllowArgs renders the pre-approved bridge tools as one --allowedTools
// flag with an exact mcp__fugue__<name> value per tool, never a pattern: a
// future bridge tool asks until its own definition opts in. No names, no flag.
func bridgeAllowArgs(names []string) ([]string, error) {
	if len(names) == 0 {
		return nil, nil
	}
	args := make([]string, 0, 1+len(names))
	args = append(args, "--allowedTools")
	for _, name := range names {
		if name == "" || len(name) > maxBridgeToolNameLength {
			return nil, errcode.New(errcode.InvalidArgument, "claude: invalid pre-approved bridge tool name")
		}
		for i := range len(name) {
			if !isBridgeToolNameChar(name[i]) {
				return nil, errcode.New(errcode.InvalidArgument, "claude: invalid pre-approved bridge tool name")
			}
		}
		args = append(args, "mcp__"+BridgeServerName+"__"+name)
	}
	return args, nil
}

// BridgeServerName is the MCP server name Claude sees; its tools are named
// mcp__fugue__<tool>.
const BridgeServerName = "fugue"

type mcpServer struct {
	Type    string            `json:"type"`
	Command string            `json:"command"`
	Args    []string          `json:"args"`
	Env     map[string]string `json:"env"`
}

// bridgeConfig renders the inline MCP configuration that makes Claude spawn
// `fugue mcp-bridge`. It names only the binary and the socket: the session
// token travels as an expanded environment entry, never in argv.
func bridgeConfig(bridge vendor.Bridge) (string, error) {
	if !filepath.IsAbs(bridge.Binary) || !filepath.IsAbs(bridge.Socket) {
		return "", errcode.New(errcode.InvalidArgument, "claude: the mcp bridge needs absolute binary and socket paths")
	}
	raw, err := json.Marshal(map[string]map[string]mcpServer{"mcpServers": {BridgeServerName: {
		Type: "stdio", Command: bridge.Binary, Args: []string{"mcp-bridge", "--socket", bridge.Socket},
		// Claude Code expands the placeholder from its own environment, where
		// the host put the token. The config carries only the placeholder, so
		// the token is in neither argv nor any file, and the bridge does not
		// depend on the CLI passing its whole environment on.
		Env: map[string]string{vendor.SessionTokenEnv: "${" + vendor.SessionTokenEnv + "}"},
	}}})
	if err != nil {
		return "", errcode.Wrap(errcode.Internal, "claude: encode the mcp bridge configuration", err)
	}
	return string(raw), nil
}
