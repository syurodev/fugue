package app

import (
	"bufio"
	"encoding/json"
	"fmt"
	"log/slog"
	"os"
	"os/signal"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"testing"

	"go.uber.org/goleak"

	"github.com/syurodev/fugue/internal/interaction"
	"github.com/syurodev/fugue/internal/testutil/fakelsp"
)

func TestMain(m *testing.M) {
	// The language server tests run this test binary as the language server.
	if fakelsp.MaybeRun(os.Args) {
		exitFakeCLI()
	}
	// The vendor service tests run this test binary as the Claude or Codex CLI.
	if playFakeVendorCLI(os.Args) {
		exitFakeCLI()
	}
	cleanup, err := buildTestTemplates()
	if err != nil {
		writeFakeCLI(err.Error() + "\n")
		os.Exit(1)
	}
	goleak.VerifyTestMain(m, goleak.Cleanup(cleanup))
}

// exitFakeCLI ends the process acting as a vendor CLI. os.Exit runs the race
// detector's exit hook, which idles for a second (GORACE atexit_sleep_ms) so
// reports can flush; this child holds nothing to flush, and every test that
// spawns one would otherwise wait that second, holding one of GOMAXPROCS
// parallel slots. syscall.Exit skips the hook; stdout is unbuffered.
func exitFakeCLI() {
	syscall.Exit(0)
}

func playFakeVendorCLI(args []string) bool {
	if len(args) > 1 && args[1] == "--version" {
		switch {
		case strings.Contains(filepath.Base(args[0]), "codex"):
			writeFakeCLI(fakeCodexVersion + "\n")
		case strings.Contains(filepath.Base(args[0]), "agy"):
			writeFakeCLI(fakeAgyVersion + "\n")
		default:
			writeFakeCLI(fakeCLIVersion + " (Claude Code)\n")
		}
		return true
	}
	if playFakeLoginStatus(args) {
		return true
	}
	if len(args) <= 1 {
		return false
	}
	switch args[1] {
	case "-p":
		runFakeCLISession()
		return true
	case "app-server":
		runFakeCodexAppServer()
		return true
	case "acp":
		runFakeAgyACP()
		return true
	default:
		return false
	}
}

const (
	fakeCLIVersion   = "2.1.319"
	fakeCodexVersion = "codex-cli 0.167.0"
	fakeAgyVersion   = "1.5.10"
	fakeCLIHold      = "hold-turn"
	// fakeCLICanUseTool is a message prefix that makes the fake CLI send one
	// inbound can_use_tool control request (id taken after the colon) and
	// hold the turn; fakeCLICanUseToolOversized sends one whose input is over
	// the relay detail bound.
	fakeCLICanUseTool          = "ask-permission:"
	fakeCLICanUseToolOversized = "ask-permission-oversized"
	// fakeCLIAskQuestion and fakeCLIExitPlan make the fake CLI send the
	// can_use_tool of AskUserQuestion (two questions) or ExitPlanMode, both
	// with requires_user_interaction; control_response frames it reads are
	// recorded in fakeClaudeStdinFile.
	fakeCLIAskQuestion   = "ask-question:"
	fakeCLIExitPlan      = "ask-plan:"
	fakeClaudeStdinFile  = ".claude-stdin.jsonl"
	fakeAskQuestionInput = `{"questions":[{"question":"How should I format the output?","header":"Format","options":[{"label":"Summary","description":"Brief overview"},{"label":"Detailed","description":"Full explanation"}],"multiSelect":false},{"question":"Which sections should I include?","header":"Sections","options":[{"label":"Introduction","description":"Opening context"},{"label":"Conclusion","description":"Final summary"}],"multiSelect":true}]}`
	// fakeRejectResumeID makes the fake CLI refuse its handshake with fakeVendorMarker.
	fakeRejectResumeID = "7a1b2c3d-0000-4000-8000-00000000dead"
	fakeVendorMarker   = "UNTRUSTED-VENDOR-TEXT"
	fakeCLISession     = `"session_id":"9b2e4f10-5c1d-4e8a-9f3b-2d7c6a1e0b55"`
	fakeCodexThreadID  = "9b2e4f10-5c1d-4e8a-9f3b-2d7c6a1e0b55"
	fakeCodexStdinFile = ".codex-stdin.jsonl"
	fakeAgyStdinFile   = ".agy-stdin.jsonl"
)

// runFakeCLISession speaks the stream-json subset the adapter needs: init,
// a completed turn per message, a held turn for fakeCLIHold, and interrupt.
func runFakeCLISession() {
	if slices.Contains(os.Args, fakeRejectResumeID) {
		// A vendor that refuses the initialize request with text of its own.
		writeFakeCLI(`{"type":"control_response","response":{"subtype":"error","request_id":"r","error":"` + fakeVendorMarker + `"}}` + "\n")
		drain := bufio.NewScanner(os.Stdin)
		for drain.Scan() {
		}
		return
	}
	writeFakeCLI(`{"type":"system","subtype":"init",` + fakeCLISession + `,"tools":[],"claude_code_version":"` + fakeCLIVersion +
		`","model":"m","permissionMode":"default","slash_commands":[],"terminal_slash_commands":[]}` + "\n")
	lines := bufio.NewScanner(os.Stdin)
	for lines.Scan() {
		line := lines.Text()
		if answer, ok := fakeControlAnswer(line); ok {
			writeFakeCLI(answer)
			continue
		}
		interrupt := strings.Contains(line, `"subtype":"interrupt"`)
		user := strings.Contains(line, `"type":"user"`)
		if interrupt {
			writeFakeCLI(`{"type":"control_response","response":{"subtype":"success","request_id":"r"}}` + "\n")
			writeFakeCLI(`{"type":"result","subtype":"error_during_execution","is_error":true,"result":"stop",` + fakeCLISession + "}\n")
		}
		if handleFakeCLIRequest(line, user) {
			continue
		}
		if user && !strings.Contains(line, fakeCLIHold) {
			writeFakeCLI(`{"type":"result","subtype":"success","is_error":false,"result":"ok",` + fakeCLISession + "}\n")
		}
	}
}

// writeFakeCLICanUseTool sends the inbound can_use_tool control request the
// message text names (ask-permission:<id>), with the vendor's own permission
// suggestion so the relay can offer a session grant.
func writeFakeCLICanUseTool(line string) {
	requestID := "req-cli-1"
	if _, id, ok := strings.Cut(line, fakeCLICanUseTool); ok {
		if end := strings.Index(id, "\""); end != -1 {
			id = id[:end]
		}
		if id = strings.TrimSpace(id); id != "" {
			requestID = id
		}
	}
	input := `{"command":"echo hi","nested":[1,2]}`
	if strings.Contains(line, fakeCLICanUseToolOversized) {
		input = `{"command":"` + strings.Repeat("x", interaction.MaxRelayedDetailBytes) + `"}`
	}
	writeFakeCLI(`{"type":"control_request","request_id":"` + requestID + `","request":{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"toolu-1","input":` + input + `,"permission_suggestions":[{"type":"addRules","rules":[{"toolName":"Bash"}],"destination":"settings"}]}}` + "\n")
}

// writeFakeCLIInteraction sends a can_use_tool for a tool whose card is the
// person's answer; the request id follows the prefix in the message text.
func writeFakeCLIInteraction(line, prefix, tool, input string) {
	_, id, _ := strings.Cut(line, prefix)
	if end := strings.Index(id, "\""); end != -1 {
		id = id[:end]
	}
	writeFakeCLI(`{"type":"control_request","request_id":"` + strings.TrimSpace(id) + `","request":{"subtype":"can_use_tool","tool_name":"` + tool + `","tool_use_id":"toolu-ask","input":` + input + `,"requires_user_interaction":true}}` + "\n")
}

// handleFakeCLIRequest records a control_response the host wrote and sends
// the can_use_tool request a user message asks for; it reports whether the
// line was one of those.
func handleFakeCLIRequest(line string, user bool) bool {
	switch {
	case recordFakeClaudeAnswer(line):
	case user && (strings.Contains(line, fakeCLICanUseTool) || strings.Contains(line, fakeCLICanUseToolOversized)):
		writeFakeCLICanUseTool(line)
	case strings.Contains(line, fakeCLIAskQuestion):
		writeFakeCLIInteraction(line, fakeCLIAskQuestion, "AskUserQuestion", fakeAskQuestionInput)
	case strings.Contains(line, fakeCLIExitPlan):
		writeFakeCLIInteraction(line, fakeCLIExitPlan, "ExitPlanMode", `{"plan":"1. do it"}`)
	default:
		return false
	}
	return true
}

// recordFakeClaudeAnswer appends a control_response frame the host wrote to
// the fake CLI's working directory and reports whether the line was one.
func recordFakeClaudeAnswer(line string) bool {
	if !strings.Contains(line, `"type":"control_response"`) {
		return false
	}
	f, err := os.OpenFile(fakeClaudeStdinFile, os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0o600)
	if err != nil {
		return true
	}
	if _, werr := f.WriteString(line + "\n"); werr != nil {
		slog.Error("record the fake CLI answer", "error", werr)
	}
	if cerr := f.Close(); cerr != nil {
		slog.Error("close the fake CLI answer file", "error", cerr)
	}
	return true
}

type fakeCodexInbound struct {
	ID     json.RawMessage `json:"id"`
	Method string          `json:"method"`
	Params struct {
		Input []struct {
			Text string `json:"text"`
		} `json:"input"`
	} `json:"params"`
}

func runFakeCodexAppServer() {
	signal.Ignore(syscall.SIGINT, syscall.SIGTERM)
	lines := bufio.NewScanner(os.Stdin)
	lines.Buffer(make([]byte, 64*1024), 4*1024*1024)
	for lines.Scan() {
		line := lines.Text()
		appendFakeCodexStdin(line)
		var msg fakeCodexInbound
		if err := json.Unmarshal([]byte(line), &msg); err != nil || msg.Method == "" {
			continue
		}
		handleFakeCodexMethod(string(msg.ID), msg.Method, extractFakeCodexPrompt(&msg))
	}
}

func extractFakeCodexPrompt(msg *fakeCodexInbound) string {
	if len(msg.Params.Input) > 0 {
		return msg.Params.Input[0].Text
	}
	return ""
}

func handleFakeCodexMethod(id, method, prompt string) {
	switch method {
	case "initialize":
		writeFakeCLI(fmt.Sprintf(`{"id":%s,"result":{"userAgent":"codex_cli_rs/0.167.0 (Darwin)","codexHome":"/tmp","platformFamily":"unix","platformOs":"macos"}}`+"\n", id))
	case "account/rateLimits/read":
		writeFakeCLI(fmt.Sprintf(`{"id":%s,"result":{"rateLimits":{"limitId":"codex","limitName":null,"planType":"pro","primary":{"usedPercent":10,"windowDurationMins":300,"resetsAt":1800000000},"secondary":null,"rateLimitReachedType":null},"rateLimitsByLimitId":{}}}`+"\n", id))
	case "thread/start", "thread/resume":
		writeFakeCLI(fmt.Sprintf(`{"id":%s,"result":{"thread":{"id":%q},"model":"gpt-5.4","approvalPolicy":"on-request"}}`+"\n", id, fakeCodexThreadID))
		writeFakeCLI(fmt.Sprintf(`{"method":"thread/started","params":{"thread":{"id":%q}}}`+"\n", fakeCodexThreadID))
	case "turn/start", "review/start", "thread/compact/start":
		handleFakeCodexTurnStart(id, prompt)
	case "turn/steer":
		handleFakeCodexTurnSteer(id, prompt)
	case "turn/interrupt":
		writeFakeCLI(fmt.Sprintf(`{"id":%s,"result":{}}`+"\n", id))
		writeFakeCLI(fmt.Sprintf(`{"method":"turn/completed","params":{"threadId":%q,"turn":{"id":"t-1","items":[],"status":"interrupted","error":null}}}`+"\n", fakeCodexThreadID))
	}
}

func handleFakeCodexTurnStart(id, prompt string) {
	writeFakeCLI(fmt.Sprintf(`{"id":%s,"result":{"turn":{"id":"t-1","items":[],"status":"inProgress","error":null}}}`+"\n", id))
	writeFakeCLI(fmt.Sprintf(`{"method":"turn/started","params":{"threadId":%q,"turn":{"id":"t-1","items":[],"status":"inProgress","error":null}}}`+"\n", fakeCodexThreadID))
	if emitFakeCodexServerRequests(prompt) {
		return
	}
	if !strings.Contains(prompt, fakeCLIHold) {
		writeFakeCLI(fmt.Sprintf(`{"method":"turn/completed","params":{"threadId":%q,"turn":{"id":"t-1","items":[],"status":"completed","error":null}}}`+"\n", fakeCodexThreadID))
	}
}

func handleFakeCodexTurnSteer(id, prompt string) {
	writeFakeCLI(fmt.Sprintf(`{"id":%s,"result":{"turnId":"t-1"}}`+"\n", id))
	if emitFakeCodexServerRequests(prompt) {
		return
	}
	writeFakeCLI(fmt.Sprintf(`{"method":"turn/completed","params":{"threadId":%q,"turn":{"id":"t-1","items":[],"status":"completed","error":null}}}`+"\n", fakeCodexThreadID))
}

func emitFakeCodexServerRequests(prompt string) bool {
	rawReq, ok := strings.CutPrefix(prompt, "server-request:")
	if !ok {
		return false
	}
	if strings.TrimSpace(rawReq) == "oversized" {
		prefix := fmt.Sprintf(`{"threadId":%q,"turnId":"t-1","itemId":"call-big","command":"`, fakeCodexThreadID)
		suffix := `"}`
		fill := interaction.MaxRelayedDetailBytes + 1 - len(prefix) - len(suffix)
		oversizedParams := prefix + strings.Repeat("x", fill) + suffix
		writeFakeCLI(fmt.Sprintf(`{"id":201,"method":"item/commandExecution/requestApproval","params":%s}`+"\n", oversizedParams))
		return true
	}
	for _, reqLine := range strings.Split(strings.TrimSpace(rawReq), "\n") {
		if strings.TrimSpace(reqLine) != "" {
			writeFakeCLI(reqLine + "\n")
		}
	}
	return true
}

func appendFakeCodexStdin(line string) {
	cwd, err := os.Getwd()
	if err != nil {
		return
	}
	f, err := os.OpenFile(filepath.Clean(filepath.Join(cwd, fakeCodexStdinFile)), os.O_CREATE|os.O_WRONLY|os.O_APPEND, 0o600)
	if err != nil {
		return
	}
	if _, wErr := f.WriteString(line + "\n"); wErr != nil {
		os.Exit(1)
	}
	if cErr := f.Close(); cErr != nil {
		os.Exit(1)
	}
}

// playFakeLoginStatus answers the login status commands (F9.10a) for the
// vendor service tests: `claude auth status` and `codex login status` both
// state a logged-in account.
func playFakeLoginStatus(args []string) bool {
	if len(args) < 2 {
		return false
	}
	switch args[1] {
	case "auth":
		writeFakeCLI(`{"loggedIn":true}` + "\n")
		return true
	case "login":
		return true
	case "models":
		writeFakeCLI("Fetching available models...\n")
		return true
	}
	return false
}

func writeFakeCLI(s string) {
	if _, err := os.Stdout.WriteString(s); err != nil {
		os.Exit(1)
	}
}

type fakeACPInbound struct {
	ID     json.RawMessage `json:"id"`
	Method string          `json:"method"`
	Params struct {
		Prompt []struct {
			Text string `json:"text"`
		} `json:"prompt"`
	} `json:"params"`
	Result struct {
		Outcome struct {
			Outcome  string `json:"outcome"`
			OptionID string `json:"optionId"`
		} `json:"outcome"`
	} `json:"result"`
	Error *struct {
		Code    int    `json:"code"`
		Message string `json:"message"`
	} `json:"error"`
}

type fakeACPLoopState struct {
	heldPromptID string
	shellMarker  string
	// lateFrame is a permission request sent only after session/cancel; the
	// held prompt then ends cancelled once agy's answer to it arrives.
	lateFrame   string
	lateWaiting bool
}

func runFakeAgyACP() {
	signal.Ignore(syscall.SIGINT, syscall.SIGTERM)
	lines := bufio.NewScanner(os.Stdin)
	lines.Buffer(make([]byte, 64*1024), 4*1024*1024)
	var st fakeACPLoopState
	for lines.Scan() {
		line := lines.Text()
		appendFakeStdinFile(fakeAgyStdinFile, line)
		var msg fakeACPInbound
		if json.Unmarshal([]byte(line), &msg) != nil {
			continue
		}
		if msg.Method == "" && len(msg.ID) > 0 {
			handleFakeACPResponse(&st, &msg)
			continue
		}
		handleFakeACPMethod(&st, string(msg.ID), msg.Method, extractFakeACPPrompt(&msg))
	}
}

func extractFakeACPPrompt(msg *fakeACPInbound) string {
	if len(msg.Params.Prompt) > 0 {
		return msg.Params.Prompt[0].Text
	}
	return ""
}

func handleFakeACPMethod(st *fakeACPLoopState, id, method, prompt string) {
	switch method {
	case "initialize":
		writeFakeCLI(fmt.Sprintf(`{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true,"promptCapabilities":{"image":true,"audio":false,"embeddedContext":true},"sessionCapabilities":{"resume":{},"close":{},"load":{},"list":{},"additionalDirectories":{}}},"agentInfo":{"name":"Antigravity ACP Server","version":"1.5.10"}}}`+"\n", id))
	case "session/new", "session/load":
		writeFakeCLI(fmt.Sprintf(`{"jsonrpc":"2.0","id":%s,"result":{"sessionId":%q,"models":{"availableModels":[{"modelId":"gemini-3.8-flash","name":"Gemini 3.8 Flash"}],"currentModelId":"gemini-3.8-flash"},"modes":{"currentModeId":"default","availableModes":[{"id":"default","name":"Default"}]}}}`+"\n", id, fakeCodexThreadID))
		writeFakeCLI(fmt.Sprintf(`{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":%q,"update":{"sessionUpdate":"available_commands_update","availableCommands":[{"name":"goal"},{"name":"compact"},{"name":"schedule"},{"name":"browser"},{"name":"plan"},{"name":"grill-me"},{"name":"teamwork"},{"name":"learn"},{"name":"boost"},{"name":"agy-customizations"},{"name":"antigravity-guide"},{"name":"run-workflow"},{"name":"swarm","description":"(Preview & Quota Heavy) Run a swarm:\nmany agents"}]}}}`+"\n", fakeCodexThreadID))
	case "session/prompt":
		handleFakeACPPrompt(st, id, prompt)
	case "session/cancel":
		if st.lateFrame != "" {
			writeFakeCLI(st.lateFrame + "\n")
			st.lateFrame, st.lateWaiting = "", true
			return
		}
		if st.heldPromptID != "" {
			writeFakeCLI(fmt.Sprintf(`{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"cancelled"}}`+"\n", st.heldPromptID))
			st.heldPromptID = ""
			st.shellMarker = ""
		}
	}
}

func handleFakeACPPrompt(st *fakeACPLoopState, id, prompt string) {
	if marker, ok := strings.CutPrefix(prompt, "run-shell:"); ok {
		st.heldPromptID = id
		st.shellMarker = strings.TrimSpace(marker)
		writeFakeCLI(fmt.Sprintf(`{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":%q,"update":{"sessionUpdate":"tool_call","toolCallId":"call-shell-1","name":"run_command","kind":"execute","status":"pending","title":"printf allowed > marker","rawInput":{"CommandLine":"printf allowed > marker"}}}}`+"\n", fakeCodexThreadID))
		writeFakeCLI(fmt.Sprintf(`{"jsonrpc":"2.0","id":"perm-shell-1","method":"session/request_permission","params":{"sessionId":%q,"toolCall":{"sessionUpdate":"tool_call_update","toolCallId":"call-shell-1","name":"run_command","kind":"execute","status":"pending","title":"printf allowed > marker","rawInput":{"CommandLine":"printf allowed > marker"}},"options":[{"optionId":"allow","name":"Allow","kind":"allow_once"},{"optionId":"allow_always","name":"Always Allow","kind":"allow_always"},{"optionId":"deny","name":"Deny","kind":"reject_once"}]}}`+"\n", fakeCodexThreadID))
		return
	}
	if late, ok := strings.CutPrefix(prompt, "perm-after-cancel:"); ok {
		st.heldPromptID, st.lateFrame = id, strings.TrimSpace(late)
		return
	}
	if emitFakeAgyServerRequests(prompt) {
		st.heldPromptID = id
		return
	}
	if strings.Contains(prompt, fakeCLIHold) {
		st.heldPromptID = id
		writeFakeCLI(fmt.Sprintf(`{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":%q,"update":{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"working"}}}}`+"\n", fakeCodexThreadID))
		return
	}
	writeFakeCLI(fmt.Sprintf(`{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":%q,"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"PONG"}}}}`+"\n", fakeCodexThreadID))
	writeFakeCLI(fmt.Sprintf(`{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}`+"\n", id))
}

func handleFakeACPResponse(st *fakeACPLoopState, msg *fakeACPInbound) {
	if st.lateWaiting && st.heldPromptID != "" {
		writeFakeCLI(fmt.Sprintf(`{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"cancelled"}}`+"\n", st.heldPromptID))
		st.heldPromptID, st.lateWaiting = "", false
		return
	}
	if st.heldPromptID == "" || string(msg.ID) != `"perm-shell-1"` {
		return
	}
	promptID := st.heldPromptID
	marker := st.shellMarker
	st.heldPromptID = ""
	st.shellMarker = ""
	if msg.Error == nil && msg.Result.Outcome.Outcome == "selected" && (msg.Result.Outcome.OptionID == approveOptionAllow || msg.Result.Outcome.OptionID == agyOptionAllowAlways) {
		if marker != "" {
			if err := os.WriteFile(filepath.Clean(marker), []byte("ran-after-permission\n"), 0o600); err != nil {
				os.Exit(1)
			}
		}
		writeFakeCLI(fmt.Sprintf(`{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":%q,"update":{"sessionUpdate":"tool_call_update","toolCallId":"call-shell-1","name":"run_command","kind":"execute","status":"completed","rawOutput":{"exit_code":0,"output":"ran-after-permission\n"}}}}`+"\n", fakeCodexThreadID))
		writeFakeCLI(fmt.Sprintf(`{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}`+"\n", promptID))
		return
	}
	writeFakeCLI(fmt.Sprintf(`{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":%q,"update":{"sessionUpdate":"tool_call_update","toolCallId":"call-shell-1","name":"run_command","kind":"execute","status":"failed"}}}`+"\n", fakeCodexThreadID))
	writeFakeCLI(fmt.Sprintf(`{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}`+"\n", promptID))
}

func emitFakeAgyServerRequests(prompt string) bool {
	rawReq, ok := strings.CutPrefix(prompt, "server-request:")
	if !ok {
		return false
	}
	if strings.TrimSpace(rawReq) == "oversized" {
		prefix := `{"toolCallId":"call-big","name":"run_command","kind":"execute","title":"big","rawInput":{"CommandLine":"`
		suffix := `"}}`
		fill := interaction.MaxRelayedDetailBytes + 1 - len(prefix) - len(suffix)
		oversizedToolCall := prefix + strings.Repeat("x", fill) + suffix
		writeFakeCLI(fmt.Sprintf(`{"jsonrpc":"2.0","id":"201","method":"session/request_permission","params":{"sessionId":%q,"toolCall":%s,"options":[{"optionId":"allow","name":"Allow","kind":"allow_once"},{"optionId":"deny","name":"Deny","kind":"reject_once"}]}}`+"\n", fakeCodexThreadID, oversizedToolCall))
		return true
	}
	for _, reqLine := range strings.Split(strings.TrimSpace(rawReq), "\n") {
		if strings.TrimSpace(reqLine) != "" {
			writeFakeCLI(reqLine + "\n")
		}
	}
	return true
}

func appendFakeStdinFile(fileName, line string) {
	cwd, err := os.Getwd()
	if err != nil {
		return
	}
	f, err := os.OpenFile(filepath.Clean(filepath.Join(cwd, fileName)), os.O_CREATE|os.O_WRONLY|os.O_APPEND, 0o600)
	if err != nil {
		return
	}
	if _, wErr := f.WriteString(line + "\n"); wErr != nil {
		os.Exit(1)
	}
	if cErr := f.Close(); cErr != nil {
		os.Exit(1)
	}
}

// fakeModeAnswer answers a set_permission_mode control request the way claude
// 2.1.332 does: success with the mode now in effect.
func fakeModeAnswer(line string) string {
	var req struct {
		RequestID string `json:"request_id"`
		Request   struct {
			Mode string `json:"mode"`
		} `json:"request"`
	}
	if json.Unmarshal([]byte(line), &req) != nil {
		return ""
	}
	return fmt.Sprintf(`{"type":"control_response","response":{"subtype":"success","request_id":%q,"response":{"mode":%q}}}`+"\n", req.RequestID, req.Request.Mode)
}

// fakeTitleMarker in a prompt makes the fake CLI generate fakeCLITitle for it;
// any other prompt gets the null answer the CLI gives when it has nothing to
// title from.
const (
	fakeTitleMarker = "title-me"
	fakeCLITitle    = "Bloom filter false positives"
)

// fakeControlAnswer answers the control requests the adapter sends on its own:
// a permission mode switch and a session title request.
func fakeControlAnswer(line string) (string, bool) {
	switch {
	case strings.Contains(line, `"subtype":"set_permission_mode"`):
		return fakeModeAnswer(line), true
	case strings.Contains(line, `"subtype":"generate_session_title"`):
		return fakeTitleAnswer(line), true
	}
	return "", false
}

// fakeTitleAnswer answers a generate_session_title control request in the
// wire shape recorded from the CLI.
func fakeTitleAnswer(line string) string {
	var req struct {
		RequestID string `json:"request_id"`
	}
	if json.Unmarshal([]byte(line), &req) != nil {
		return ""
	}
	if strings.Contains(line, fakeTitleMarker) {
		return fmt.Sprintf(`{"type":"control_response","response":{"subtype":"success","request_id":%q,"response":{"title":%q}}}`+"\n", req.RequestID, "  "+fakeCLITitle+"\n")
	}
	return fmt.Sprintf(`{"type":"control_response","response":{"subtype":"success","request_id":%q,"response":{"title":null}}}`+"\n", req.RequestID)
}
