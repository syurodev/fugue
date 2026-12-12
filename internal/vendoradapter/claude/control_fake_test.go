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
	// fakeControlTurnConfigDir plays a session whose turn stays running until
	// an interrupt arrives, then sends an inbound can_use_tool;
	// fakeControlDialogConfigDir sends a request_user_dialog instead.
	fakeControlTurnConfigDir   = "/session/control-turn"
	fakeControlDialogConfigDir = "/session/control-dialog"
	// fakeControlEchoConfigDir echoes the host's answer back like the real
	// CLI does for an accepted one; fakeControlCancelConfigDir withdraws the
	// pending request with control_cancel_request when it is interrupted.
	fakeControlEchoConfigDir   = "/session/control-echo"
	fakeControlCancelConfigDir = "/session/control-cancel"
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
	if envHasPrefix("CLAUDE_CONFIG_DIR=" + fakeControlTurnConfigDir) {
		runControlTurnSession(controlTurnPlan{})
		return true
	}
	if envHasPrefix("CLAUDE_CONFIG_DIR=" + fakeControlDialogConfigDir) {
		runControlTurnSession(controlTurnPlan{dialog: true})
		return true
	}
	if envHasPrefix("CLAUDE_CONFIG_DIR=" + fakeControlEchoConfigDir) {
		runControlTurnSession(controlTurnPlan{echo: true})
		return true
	}
	if envHasPrefix("CLAUDE_CONFIG_DIR=" + fakeControlCancelConfigDir) {
		runControlTurnSession(controlTurnPlan{cancelOnInterrupt: true})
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
	if answerFakeMCPControl(variant, id, line) || answerFakeTaskControl(variant, id, line) {
		return
	}
	switch {
	case strings.Contains(line, `"subtype":"initialize"`):
		writeOut(fmt.Sprintf(`{"type":"control_response","response":{"subtype":"success","request_id":%q,"response":{"commands":[]}}}`+"\n", id))
	case strings.Contains(line, `"subtype":"`+controlSetModel+`"`):
		answerFakeSetModel(variant, id, line)
	case strings.Contains(line, `"subtype":"`+controlGetContextUsage+`"`):
		answerFakeContextUsage(variant, id)
	case strings.Contains(line, `"subtype":"`+controlGenerateTitle+`"`):
		answerFakeGenerateTitle(variant, id, line)
	case strings.Contains(line, `"subtype":"`+controlRenameSession+`"`):
		answerFakeRenameSession(variant, id, line)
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

// answerFakeRenameSession plays the CLI's rename_session: the success answer
// carries no payload and the accepted name comes back as a session_title_changed
// frame ahead of it, as recorded from claude 2.1.346; the refuse variant
// answers with the vendor's own error text.
func answerFakeRenameSession(variant, id, line string) {
	var req struct {
		Request struct {
			Title string `json:"title"`
		} `json:"request"`
	}
	if json.Unmarshal([]byte(line), &req) != nil {
		os.Exit(1)
	}
	if variant == fakeControlRefuseConfigDir {
		writeFakeControlError(id)
		return
	}
	writeOut(fmt.Sprintf(`{"type":"system","subtype":"session_title_changed","title":%q,"uuid":"title-uuid","session_id":"session-test-control"}`+"\n", req.Request.Title))
	writeOut(fmt.Sprintf(`{"type":"control_response","response":{"subtype":"success","request_id":%q}}`+"\n", id))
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

// answerFakeMCPControl answers the live MCP server controls; it reports
// whether the line was one of them.
func answerFakeMCPControl(variant, id, line string) bool {
	switch {
	case strings.Contains(line, `"subtype":"`+controlMCPStatus+`"`):
		if variant == fakeControlRefuseConfigDir {
			writeFakeControlError(id)
			return true
		}
		writeOut(fmt.Sprintf(`{"type":"control_response","response":{"subtype":"success","request_id":%q,"response":{"servers":[{"name":"fugue-bridge","status":"connected"},{"name":"search","status":"needs-authentication"}]}}}`+"\n", id))
	case strings.Contains(line, `"subtype":"`+controlMCPAuthenticate+`"`):
		if variant == fakeControlRefuseConfigDir {
			writeFakeControlError(id)
			return true
		}
		writeOut(fmt.Sprintf(`{"type":"control_response","response":{"subtype":"success","request_id":%q,"response":{"authUrl":%q,"callbackExpected":true}}}`+"\n", id, fakeControlAuthURL))
	case strings.Contains(line, `"subtype":"`+controlMCPToggle+`"`),
		strings.Contains(line, `"subtype":"`+controlMCPReconnect+`"`),
		strings.Contains(line, `"subtype":"`+controlMCPCallbackURL+`"`):
		if variant == fakeControlRefuseConfigDir {
			writeFakeControlError(id)
		} else {
			writeOut(fmt.Sprintf(`{"type":"control_response","response":{"subtype":"success","request_id":%q,"response":{}}}`+"\n", id))
		}
	default:
		return false
	}
	return true
}

// answerFakeTaskControl answers the queue and background task controls; it
// reports whether the line was one of them.
func answerFakeTaskControl(variant, id, line string) bool {
	switch {
	case strings.Contains(line, `"subtype":"`+controlCancelAsyncMessage+`"`):
		if variant == fakeControlRefuseConfigDir {
			writeFakeControlError(id)
			return true
		}
		writeOut(fmt.Sprintf(`{"type":"control_response","response":{"subtype":"success","request_id":%q,"response":{"cancelled":true}}}`+"\n", id))
	case strings.Contains(line, `"subtype":"`+controlStopTask+`"`),
		strings.Contains(line, `"subtype":"`+controlBackgroundTasks+`"`):
		if variant == fakeControlRefuseConfigDir {
			writeFakeControlError(id)
			return true
		}
		writeOut(fmt.Sprintf(`{"type":"control_response","response":{"subtype":"success","request_id":%q,"response":{"background":true}}}`+"\n", id))
	default:
		return false
	}
	return true
}

// controlTurnPlan picks what the turn fake does besides asking: a dialog
// instead of a permission, an echo of the host's answer, or a withdrawal of
// the pending request on interrupt.
type controlTurnPlan struct {
	dialog, echo, cancelOnInterrupt bool
}

// runControlTurnSession plays a CLI whose turns stay running until the host
// interrupts them: a cancel_queued interrupt is answered with a receipt and
// then the turn ends, and the first user message is followed by one inbound
// control_request (a permission ask, or a dialog in the dialog variant).
func runControlTurnSession(plan controlTurnPlan) {
	scanner := bufio.NewScanner(os.Stdin)
	asked := false
	for scanner.Scan() {
		line := scanner.Text()
		recordFakeControlStdin(line)
		switch {
		case strings.Contains(line, `"subtype":"initialize"`):
			id := controlRequestID(line)
			writeOut(fmt.Sprintf(`{"type":"control_response","response":{"subtype":"success","request_id":%q,"response":{"commands":[]}}}`+"\n", id))
		case strings.Contains(line, `"type":"user"`) && !asked:
			asked = true
			writeFakeInboundControl(plan.dialog)
		case strings.Contains(line, `"subtype":"`+controlInterrupt+`"`):
			id := controlRequestID(line)
			if plan.cancelOnInterrupt {
				writeOut(`{"type":"control_cancel_request","request_id":"req-cli-1"}` + "\n")
			}
			writeOut(fmt.Sprintf(`{"type":"control_response","response":{"subtype":"success","request_id":%q,"response":{"cancelled":["uuid-queued-1"],"still_queued":[]}}}`+"\n", id))
			writeOut(`{"type":"result","subtype":"success","is_error":false,"result":"interrupted","session_id":"uuid-fake"}` + "\n")
		case strings.Contains(line, `"type":"control_response"`):
			// The host's answer to an inbound request: recorded, and echoed
			// back only where the real CLI would (an accepted answer).
			if plan.echo {
				writeOut(line + "\n")
			}
		}
	}
	os.Exit(0)
}

// fakeControlAuthURL is the OAuth URL the authenticate fake reports; the
// code in it is the secret the tests must never find in a log or an error.
const fakeControlAuthURL = "https://mcp.example/oauth?code=secret-auth-code-xyz"

// fakeControlCallbackURL is the URL the tests hand back to the CLI; its code
// is a second secret with the same rule.
const fakeControlCallbackURL = "https://callback.example/done?code=secret-callback-code-xyz"

// writeFakeInboundControl sends the inbound control_request the real CLI
// sends for a permission ask (or, in the dialog variant, for its dialog).
func writeFakeInboundControl(dialog bool) {
	if dialog {
		writeOut(`{"type":"control_request","request_id":"req-cli-1","request":{"subtype":"request_user_dialog","tool_use_id":"toolu-1","dialog":{"kind":"ask_user_question","questions":[{"question":"Which database?","options":[{"label":"Postgres"},{"label":"SQLite"}]}]}}}` + "\n")
		return
	}
	writeOut(`{"type":"control_request","request_id":"req-cli-1","request":{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"toolu-1","input":{"command":"rm -rf build"},"permission_suggestions":[{"type":"addRules","rules":[{"toolName":"Bash"}],"destination":"settings"}]}}` + "\n")
}

// fakeGeneratedTitle is the title the ok-variant fake generates, with the
// newline and padding a real answer must not be trusted to be free of.
const fakeGeneratedTitle = "  Bloom filter\nfalse positives  "

// fakeNullTitleMarker in the description makes the fake answer {title: null},
// the way the CLI does when there is nothing to title from.
const fakeNullTitleMarker = "no-title-please"

// answerFakeGenerateTitle answers generate_session_title in the wire shape
// recorded from the CLI: a null title for the marker, the vendor's own error
// for the refuse variant, a title otherwise.
func answerFakeGenerateTitle(variant, id, line string) {
	switch {
	case variant == fakeControlRefuseConfigDir:
		writeFakeControlError(id)
	case strings.Contains(line, fakeNullTitleMarker):
		writeOut(fmt.Sprintf(`{"type":"control_response","response":{"subtype":"success","request_id":%q,"response":{"title":null}}}`+"\n", id))
	default:
		writeOut(fmt.Sprintf(`{"type":"control_response","response":{"subtype":"success","request_id":%q,"response":{"title":%q}}}`+"\n", id, fakeGeneratedTitle))
	}
}
