package claude

import (
	"bufio"
	"encoding/json"
	"fmt"
	"os"
	"strings"
)

// The FUG-187 fakes: a CLI that answers the initialize, set_model and
// get_context_usage control requests, and records every stdin line so a test
// can see exactly what the adapter sent.
const (
	fakeControlOKConfigDir         = "/session/control-ok"
	fakeControlRefuseConfigDir     = "/session/control-refuse"
	fakeControlEmptyUsageConfigDir = "/session/control-empty-usage"
	// fakeControlStdinFile is written in the fake's working directory.
	fakeControlStdinFile  = ".claude-control-stdin.jsonl"
	fakeControlVendorText = "vendor-control-secret"
	fakeControlModel      = "claude-opus-4-6"
)

func fakeControlVariant() (string, bool) {
	for _, dir := range []string{fakeControlOKConfigDir, fakeControlRefuseConfigDir, fakeControlEmptyUsageConfigDir} {
		if envHasPrefix("CLAUDE_CONFIG_DIR=" + dir) {
			return dir, true
		}
	}
	return "", false
}

// runVariantSession dispatches the config-dir fakes that answer control
// requests; it reports whether one ran.
func runVariantSession() bool {
	if variant, ok := fakeControlVariant(); ok {
		runControlParitySession(variant)
		return true
	}
	if variant, ok := fakeModeVariant(); ok {
		runPermissionModeSession(variant)
		return true
	}
	return false
}

// recordFakeControlStdin appends one stdin line to the fake's recording file
// in its working directory; the tests read the file back to see what the
// adapter sent.
func recordFakeControlStdin(line string) {
	f, err := os.OpenFile(fakeControlStdinFile, os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0o600)
	if err != nil {
		os.Exit(1)
	}
	_, werr := f.WriteString(line + "\n")
	cerr := f.Close()
	if werr != nil || cerr != nil {
		os.Exit(1)
	}
}

// runControlParitySession plays the CLI's control surface: initialize answers
// success, set_model echoes the model it accepted, get_context_usage answers
// with a fixed breakdown, and a user message ends the turn.
func runControlParitySession(variant string) {
	scanner := bufio.NewScanner(os.Stdin)
	for scanner.Scan() {
		line := scanner.Text()
		recordFakeControlStdin(line)
		if strings.Contains(line, `"type":"user"`) {
			writeOut(`{"type":"result","subtype":"success","is_error":false,"result":"ok","session_id":"uuid-fake"}` + "\n")
			continue
		}
		if id := controlRequestID(line); id != "" {
			answerFakeControl(variant, id, line)
		}
	}
	os.Exit(0)
}

// answerFakeControl answers one control_request by its subtype.
func answerFakeControl(variant, id, line string) {
	switch {
	case strings.Contains(line, `"subtype":"initialize"`):
		writeOut(fmt.Sprintf(`{"type":"control_response","response":{"subtype":"success","request_id":%q,"response":{"commands":[]}}}`+"\n", id))
	case strings.Contains(line, `"subtype":"`+controlSetModel+`"`):
		answerFakeSetModel(variant, id, line)
	case strings.Contains(line, `"subtype":"`+controlGetContextUsage+`"`):
		answerFakeContextUsage(variant, id)
	}
}

func answerFakeSetModel(variant, id, line string) {
	var req struct {
		Request struct {
			Model string `json:"model"`
		} `json:"request"`
	}
	if json.Unmarshal([]byte(line), &req) != nil {
		os.Exit(1)
	}
	if variant == fakeControlRefuseConfigDir {
		writeFakeControlError(id)
		return
	}
	writeOut(fmt.Sprintf(`{"type":"control_response","response":{"subtype":"success","request_id":%q,"response":{"model":%q}}}`+"\n", id, req.Request.Model))
}

// fakeControlUsage is the fixed breakdown the ok-variant fake reports: two
// windows spelled differently (the raw window wins), a percentage, an
// auto-compact threshold and a deferred category row.
const fakeControlUsage = `"model":"claude-opus-4-6","totalTokens":48000,"rawMaxTokens":200000,"percentage":24,"isAutoCompactEnabled":true,"autoCompactThreshold":160000,"categories":[{"name":"System prompt","tokens":2000},{"name":"Tools","tokens":11000,"isDeferred":true},{"name":"Messages","tokens":35000}]`

func answerFakeContextUsage(variant, id string) {
	switch variant {
	case fakeControlRefuseConfigDir:
		writeFakeControlError(id)
	case fakeControlEmptyUsageConfigDir:
		writeOut(fmt.Sprintf(`{"type":"control_response","response":{"subtype":"success","request_id":%q,"response":{}}}`+"\n", id))
	default:
		writeOut(fmt.Sprintf(`{"type":"control_response","response":{"subtype":"success","request_id":%q,"response":{`+fakeControlUsage+`}}}`+"\n", id))
	}
}

// writeFakeControlError answers with the vendor's own error text, which the
// adapter must never echo.
func writeFakeControlError(id string) {
	writeOut(fmt.Sprintf(`{"type":"control_response","response":{"subtype":"error","request_id":%q,"error":%q,"error_code":"unsupported"}}`+"\n", id, fakeControlVendorText))
}
