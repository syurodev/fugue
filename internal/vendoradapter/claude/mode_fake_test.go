package claude

import (
	"bufio"
	"encoding/json"
	"fmt"
	"os"
	"strings"
)

// The FUG-134 fakes: a CLI that answers the initialize and set_permission_mode
// control requests the way claude 2.1.332 does (measured on the real CLI with
// no prompt sent), and records every stdin line so a test can see exactly what
// the adapter sent.
const (
	fakeModeConfigDir       = "/session/mode-ok"
	fakeModeRefuseConfigDir = "/session/mode-refuse"
	fakeModeClampConfigDir  = "/session/mode-clamp"
	// fakeModeStdinFile is written in the fake's working directory.
	fakeModeStdinFile = ".claude-mode-stdin.jsonl"
	// fakeModeVendorText is vendor error text the host must never echo.
	fakeModeVendorText = "vendor-says-secret-detail"
)

func fakeModeVariant() (string, bool) {
	for _, dir := range []string{fakeModeConfigDir, fakeModeRefuseConfigDir, fakeModeClampConfigDir} {
		if envHasPrefix("CLAUDE_CONFIG_DIR=" + dir) {
			return dir, true
		}
	}
	return "", false
}

func recordFakeModeStdin(line string) {
	f, err := os.OpenFile(fakeModeStdinFile, os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0o600)
	if err != nil {
		os.Exit(1)
	}
	_, werr := f.WriteString(line + "\n")
	cerr := f.Close()
	if werr != nil || cerr != nil {
		os.Exit(1)
	}
}

// runPermissionModeSession plays claude 2.1.332: the initialize answer carries
// current_permission_mode (the CLI's alias "manual" for default), and
// set_permission_mode answers with the mode now in effect.
func runPermissionModeSession(variant string) {
	scanner := bufio.NewScanner(os.Stdin)
	for scanner.Scan() {
		line := scanner.Text()
		recordFakeModeStdin(line)
		id := controlRequestID(line)
		switch {
		case strings.Contains(line, `"subtype":"initialize"`):
			writeOut(fmt.Sprintf(`{"type":"control_response","response":{"subtype":"success","request_id":%q,"response":{"commands":[],"current_permission_mode":"manual"}}}`+"\n", id))
		case strings.Contains(line, `"subtype":"set_permission_mode"`):
			answerFakeModeSwitch(variant, id, line)
		case strings.Contains(line, `"type":"user"`):
			writeOut(`{"type":"result","subtype":"success","is_error":false,"result":"ok","session_id":"uuid-fake"}` + "\n")
		}
	}
	os.Exit(0)
}

func answerFakeModeSwitch(variant, id, line string) {
	var req struct {
		Request struct {
			Mode string `json:"mode"`
		} `json:"request"`
	}
	if json.Unmarshal([]byte(line), &req) != nil {
		os.Exit(1)
	}
	switch variant {
	case fakeModeRefuseConfigDir:
		writeOut(fmt.Sprintf(`{"type":"control_response","response":{"subtype":"error","request_id":%q,"error":%q,"error_code":"auto_mode_unavailable"}}`+"\n", id, fakeModeVendorText))
	case fakeModeClampConfigDir:
		writeOut(fmt.Sprintf(`{"type":"control_response","response":{"subtype":"success","request_id":%q,"response":{"mode":"default"}}}`+"\n", id))
	default:
		writeOut(fmt.Sprintf(`{"type":"control_response","response":{"subtype":"success","request_id":%q,"response":{"mode":%q}}}`+"\n", id, req.Request.Mode))
	}
}
