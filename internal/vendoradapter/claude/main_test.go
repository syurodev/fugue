package claude

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io/fs"
	"os"
	"os/signal"
	"path/filepath"
	"strings"
	"testing"

	"go.uber.org/goleak"
	"golang.org/x/sys/unix"

	"github.com/syurodev/fugue/internal/platform/supervise"
)

// The fake claude's sentinels: a CLAUDE_CONFIG_DIR that makes the version
// command exit non-zero, hang forever, or flood stdout. fixtureCLI is the
// pinned version the fixtures were recorded from.
const (
	fakeFailConfigDir                    = "/probe/fail"
	fakeHangConfigDir                    = "/probe/hang"
	fakeFloodConfigDir                   = "/probe/flood"
	fakeNoInitConfigDir                  = "/session/no-init"
	fakeIgnoreInterruptConfigDir         = "/session/ignore-interrupt"
	fakeFrameTooLargeConfigDir           = "/session/frame-too-large"
	fakeCheckEnvConfigDir                = "/session/check-env"
	fakePrintArgvConfigDir               = "/session/print-argv"
	fakeFutureVersionConfigDir           = "/session/future-version"
	fakeNeverReadStdinConfigDir          = "/session/never-read-stdin"
	fakeContinuousOutputConfigDir        = "/session/continuous-output"
	fakeCrashConfigDir                   = "/session/crash"
	fakeReplaySteerFixtureConfigDir      = "/session/replay-steer-fixture"
	fakeReplayLateSteerAbsorbedConfigDir = "/session/replay-late-steer-absorbed"
	fakeReplayResumeConfigDir            = "/session/replay-subagent-resume"
	fakeInitializeLateInitConfigDir      = "/session/initialize-late-init"
	fakeInitializeErrorConfigDir         = "/session/initialize-error"
	fakeListingRecordPrefix              = "/listing/record:"
	fakeListingHangConfigDir             = "/listing/hang"
	fakeListingErrorConfigDir            = "/listing/error"
	fakeAuthLoggedInConfigDir            = "/auth/logged-in"
	fakeAuthLoggedOutConfigDir           = "/auth/logged-out"
	fakeAuthGarbageConfigDir             = "/auth/garbage"
	fakeAuthHangConfigDir                = "/auth/hang"
	fixtureCLI                           = "2.1.319"
	evidenceCLI                          = "2.1.331"
	futureCLI                            = "99.0.0"
)

// writeOut writes the fake CLI's stdout, exiting on failure like a real CLI
// would on a broken pipe.
func writeOut(s string) {
	if _, err := os.Stdout.WriteString(s); err != nil {
		os.Exit(1)
	}
}

func TestMain(m *testing.M) {
	if len(os.Args) > 1 && os.Args[1] == "--version" {
		runFakeClaude()
		os.Exit(0)
	}
	if len(os.Args) > 1 && os.Args[1] == "auth" {
		runFakeClaudeAuthStatus()
		os.Exit(0)
	}
	if len(os.Args) > 1 && os.Args[1] == "-p" {
		runFakeClaudeSession()
		os.Exit(0)
	}
	// The golden rewrite flag is registered here, not as a package variable,
	// so the package owns no mutable globals; the golden test reads it back
	// through flag.Lookup.
	flag.Bool("update", false, "rewrite the golden transcript files")
	goleak.VerifyTestMain(m)
}

// goldensRequested reports whether -update was passed.
func goldensRequested() bool {
	f := flag.Lookup("update")
	return f != nil && f.Value.String() == "true"
}

// runFakeClaude answers `claude --version` with the tested version string,
// after checking its own environment the way a leak would surface it: a
// forbidden variable or a non-dumb TERM yields an unparseable version, and
// the sentinel CLAUDE_CONFIG_DIR makes the command fail outright. This is
// the internal/process re-exec pattern: the test binary plays the CLI.
func runFakeClaude() {
	if envHasPrefix("FUGUE_VAULT_KEY=") || envHasPrefix("FUGUE_TEST_OUTER_SECRET=") || envHasPrefix("ANTHROPIC_API_KEY=") {
		writeOut("leaked-env\n")
		return
	}
	if !envHasPrefix("TERM=dumb") {
		writeOut("bad-term\n")
		return
	}
	if envHasPrefix("CLAUDE_CONFIG_DIR=" + fakeFailConfigDir) {
		os.Exit(1)
	}
	if envHasPrefix("CLAUDE_CONFIG_DIR=" + fakeHangConfigDir) {
		hangForever()
		return
	}
	if envHasPrefix("CLAUDE_CONFIG_DIR=" + fakeFloodConfigDir) {
		floodOut()
		return
	}
	if envHasPrefix("CLAUDE_CONFIG_DIR=" + fakeFutureVersionConfigDir) {
		writeOut(futureCLI + " (Claude Code)\n")
		return
	}
	writeOut(fixtureCLI + " (Claude Code)\n")
}

// runFakeClaudeAuthStatus plays `claude auth status --json`: the recorded
// 2.1.325 documents for the logged-in and logged-out sentinels, garbage for a
// CLI that prints something else, and nothing for the default home. A leaked
// Fugue secret in the environment makes it print a document that is not a
// status, so the login stays unknown and the test notices.
func runFakeClaudeAuthStatus() {
	if envHasPrefix("FUGUE_VAULT_KEY=") || envHasPrefix("FUGUE_TEST_OUTER_SECRET=") || envHasPrefix("ANTHROPIC_API_KEY=") {
		writeOut("leaked-env\n")
		return
	}
	record := func(name string) {
		doc, err := fs.ReadFile(os.DirFS(filepath.Join("testdata", "fixtures")), name)
		if err != nil {
			os.Exit(2)
		}
		writeOut(string(doc))
	}
	switch {
	case envHasPrefix("CLAUDE_CONFIG_DIR=" + fakeAuthLoggedInConfigDir):
		record("claude-2.1.325-auth-status-logged-in.json")
	case envHasPrefix("CLAUDE_CONFIG_DIR=" + fakeAuthLoggedOutConfigDir):
		record("claude-2.1.325-auth-status-logged-out.json")
		os.Exit(1)
	case envHasPrefix("CLAUDE_CONFIG_DIR=" + fakeAuthGarbageConfigDir):
		writeOut("{not json\n")
	case envHasPrefix("CLAUDE_CONFIG_DIR=" + fakeAuthHangConfigDir):
		hangForever()
	}
}

// hangForever blocks until the process is killed. Waiting on a signal channel
// keeps the runtime's deadlock detector quiet, unlike a bare channel receive.
func hangForever() {
	sig := make(chan os.Signal, 1)
	signal.Notify(sig, os.Interrupt)
	<-sig
}

// hangUntilStdinHUP blocks until stdin's write end is closed (POLLHUP) or SIGINT
// is received, without reading any data from stdin.
func pollStdinClosed(fds []unix.PollFd) bool {
	n, err := unix.Poll(fds, 50)
	if err != nil {
		return !errors.Is(err, unix.EINTR)
	}
	return n > 0 && (fds[0].Revents&(unix.POLLHUP|unix.POLLERR|unix.POLLNVAL)) != 0
}

func monitorStdinHUP(ctx context.Context, hupCh chan struct{}) {
	fds := []unix.PollFd{{Fd: 0, Events: unix.POLLIN}}
	for {
		if ctx.Err() != nil || pollStdinClosed(fds) {
			close(hupCh)
			return
		}
	}
}

func hangUntilStdinHUP() {
	sig := make(chan os.Signal, 1)
	signal.Notify(sig, os.Interrupt)
	hupCh := make(chan struct{})
	_ = supervise.Go(context.Background(), "fake.stdin_hup", func(ctx context.Context) error {
		monitorStdinHUP(ctx, hupCh)
		return nil
	})
	select {
	case <-sig:
	case <-hupCh:
	}
}

// floodOut writes up to 64 MiB of stdout, stopping at the first write error
// (the probe killed it or closed the pipe).
func floodOut() {
	chunk := strings.Repeat("x", 64<<10)
	for range 1024 {
		if _, err := os.Stdout.WriteString(chunk); err != nil {
			return
		}
	}
}

// envHasPrefix reports whether the process environment holds an entry with
// the prefix; the fake reads os.Environ because os.Getenv belongs to
// internal/config (forbidigo).
func envHasPrefix(prefix string) bool {
	for _, entry := range os.Environ() {
		if strings.HasPrefix(entry, prefix) {
			return true
		}
	}
	return false
}

func checkSpecialStartupEnv() bool {
	if envHasPrefix("CLAUDE_CONFIG_DIR=" + fakeCrashConfigDir) {
		os.Exit(1)
	}
	if envHasPrefix("CLAUDE_CONFIG_DIR=" + fakeNoInitConfigDir) {
		hangForever()
		return true
	}
	if envHasPrefix("CLAUDE_CONFIG_DIR=" + fakeCheckEnvConfigDir) {
		if envHasPrefix("FUGUE_") || envHasPrefix("ANTHROPIC_") || !envHasPrefix("TERM=dumb") {
			os.Exit(2)
		}
	}
	return false
}

func handleEarlyExitEnvs() bool {
	if envHasPrefix("CLAUDE_CONFIG_DIR=" + fakeFrameTooLargeConfigDir) {
		large := bytes.Repeat([]byte("X"), 8*1024*1024+1024)
		large = append(large, '\n')
		// The reader gives up at the frame limit and closes its end while the
		// last bytes are still being written; a fake that died of that broken
		// pipe would be gone before the stop order ran.
		signal.Ignore(unix.SIGPIPE)
		if _, err := os.Stdout.Write(large); err != nil {
			// The reader's close is expected; nothing to report.
			_ = err
		}
		// Stay alive until the stop order's protocol interrupt arrives. The
		// initialize request is already waiting on stdin, so exiting on the first
		// line made the process exit before the stop order ran whenever the
		// write finished first (always, without the race detector's slowdown),
		// and the tests that expect its escalation steps failed.
		scanner := bufio.NewScanner(os.Stdin)
		for scanner.Scan() {
			if strings.Contains(scanner.Text(), `"interrupt"`) {
				os.Exit(0)
			}
		}
		return true
	}
	if envHasPrefix("CLAUDE_CONFIG_DIR=" + fakePrintArgvConfigDir) {
		argvBytes, err := json.Marshal(os.Args)
		if err != nil {
			os.Exit(1)
		}
		writeOut(fmt.Sprintf(`{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":%s}]},"session_id":"uuid-fake"}`+"\n", string(argvBytes)))
		writeOut(`{"type":"result","subtype":"success","is_error":false,"result":"argv-printed","session_id":"uuid-fake"}` + "\n")
		return true
	}
	return false
}

func fakeInitJSON() string {
	return fakeInitJSONFor("uuid-fake")
}

func fakeInitJSONFor(sessionID string) string {
	version := fixtureCLI
	if envHasPrefix("CLAUDE_CONFIG_DIR=" + fakeFutureVersionConfigDir) {
		version = futureCLI
	}
	return fmt.Sprintf(`{"type":"system","subtype":"init","session_id":"%s","tools":["Bash","Edit","Read","Task","Write"],"claude_code_version":"%s","model":"claude-sonnet-5-5","permissionMode":"default","slash_commands":["clear","compact"],"terminal_slash_commands":[]}`+"\n", sessionID, version)
}

func startContinuousOutput() {
	supervise.Go(context.Background(), "fake.stdin_reader", func(taskCtx context.Context) error {
		scanner := bufio.NewScanner(os.Stdin)
		for scanner.Scan() {
			if strings.Contains(scanner.Text(), `"interrupt"`) {
				writeOut(`{"type":"result","subtype":"success","is_error":false,"result":"interrupted","session_id":"uuid-fake"}` + "\n")
			}
		}
		// Like the real CLI, leave when the host closes stdin, so a test
		// that closes the session does not wait on an escalation timer.
		os.Exit(0)
		return nil
	})
	for i := 0; ; i++ {
		writeOut(fmt.Sprintf(`{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"chunk-%d"}]},"session_id":"uuid-fake"}`+"\n", i))
	}
}

func runFakeClaudeSession() {
	if checkSpecialStartupEnv() {
		return
	}
	if envHasPrefix("CLAUDE_CONFIG_DIR=" + fakeReplaySteerFixtureConfigDir) {
		runReplaySteerFixture()
		return
	}
	if envHasPrefix("CLAUDE_CONFIG_DIR=" + fakeReplayLateSteerAbsorbedConfigDir) {
		runReplayLateSteerAbsorbedFixture()
		return
	}
	if envHasPrefix("CLAUDE_CONFIG_DIR=" + fakeInitializeLateInitConfigDir) {
		runInitializeLateInitSession()
		return
	}
	if envHasPrefix("CLAUDE_CONFIG_DIR=" + fakeInitializeErrorConfigDir) {
		runInitializeErrorSession()
		return
	}
	if path, listing := fakeListingRecordPath(); listing {
		runListingSession(path)
		return
	}
	if runVariantSession() {
		return
	}

	writeOut(fakeInitJSON())

	if handleEarlyExitEnvs() {
		return
	}
	if envHasPrefix("CLAUDE_CONFIG_DIR=" + fakeNeverReadStdinConfigDir) {
		hangUntilStdinHUP()
		return
	}
	if envHasPrefix("CLAUDE_CONFIG_DIR=" + fakeContinuousOutputConfigDir) {
		startContinuousOutput()
	}

	scanner := bufio.NewScanner(os.Stdin)
	for scanner.Scan() {
		handleFakeClaudeLine(scanner.Text())
	}
	os.Exit(0)
}

// controlRequestID extracts the request_id of a stdin control_request line so
// the fake echoes it the way the real CLI does.
func controlRequestID(line string) string {
	var req struct {
		RequestID string `json:"request_id"`
	}
	if json.Unmarshal([]byte(line), &req) != nil {
		return ""
	}
	return req.RequestID
}

// resumeIDFromArgv reads the --resume value from the fake CLI's own argv: a
// resumed session reports the resumed id as its session id (FUG-123).
func resumeIDFromArgv() string {
	for i, arg := range os.Args {
		if arg == "--resume" && i+1 < len(os.Args) {
			return os.Args[i+1]
		}
	}
	return "uuid-fake"
}

// runInitializeLateInitSession plays claude 2.1.331: the initialize control
// request is answered at once with the caller's request id, but system/init
// waits for the first user message, which also starts the only turn.
func runInitializeLateInitSession() {
	scanner := bufio.NewScanner(os.Stdin)
	initSent := false
	for scanner.Scan() {
		line := scanner.Text()
		if strings.Contains(line, `"subtype":"initialize"`) {
			writeOut(fmt.Sprintf(`{"type":"control_response","response":{"subtype":"success","request_id":%q,"response":{"commands":["clear"],"models":["claude-sonnet-5-5"]}}}`+"\n", controlRequestID(line)))
			continue
		}
		if !strings.Contains(line, `"type":"user"`) {
			continue
		}
		if !initSent {
			initSent = true
			writeOut(fakeInitJSONFor(resumeIDFromArgv()))
			writeOut(`{"type":"system","subtype":"status","session_id":"` + resumeIDFromArgv() + `","status":"idle","user_message_uuids":[],"uuid":"uuid-status-1"}` + "\n")
		}
		writeOut(`{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"fake late-init reply"}]},"session_id":"` + resumeIDFromArgv() + `"}` + "\n")
		writeOut(`{"type":"result","subtype":"success","is_error":false,"result":"fake late-init reply","session_id":"` + resumeIDFromArgv() + `"}` + "\n")
	}
	os.Exit(0)
}

// runInitializeErrorSession answers the initialize control request with the
// CLI's error shape and exits: the adapter must fail typed, never time out.
func runInitializeErrorSession() {
	scanner := bufio.NewScanner(os.Stdin)
	for scanner.Scan() {
		line := scanner.Text()
		if strings.Contains(line, `"subtype":"initialize"`) {
			writeOut(fmt.Sprintf(`{"type":"control_response","response":{"subtype":"error","request_id":%q,"error":"initialize refused by the fake CLI"}}`+"\n", controlRequestID(line)))
			os.Exit(0)
		}
	}
	os.Exit(0)
}

// claudeConfigDirEnv returns the fake's CLAUDE_CONFIG_DIR sentinel, the way
// the replay fixtures read their target path.
func claudeConfigDirEnv() string {
	for _, entry := range os.Environ() {
		if after, ok := strings.CutPrefix(entry, "CLAUDE_CONFIG_DIR="); ok {
			return after
		}
	}
	return ""
}

// fakeListingRecordPath reports whether this spawn is a listing sentinel and
// returns its record path; "" for the hang and error sentinels.
func fakeListingRecordPath() (string, bool) {
	dir := claudeConfigDirEnv()
	switch {
	case strings.HasPrefix(dir, fakeListingRecordPrefix):
		return strings.TrimPrefix(dir, fakeListingRecordPrefix), true
	case dir == fakeListingHangConfigDir, dir == fakeListingErrorConfigDir:
		return "", true
	}
	return "", false
}

// runListingSession plays the listing spawn of FUG-125: the initialize
// control request is answered with the measured 2.1.331 models shape and the
// fake then waits for stdin's end like the real CLI does before its first
// user message. With a record path it first writes its argv and working
// directory there, so the test pins the measured listing flags and the
// neutral directory. The hang and error sentinels share the same loop.
func runListingSession(recordPath string) {
	if envHasPrefix("CLAUDE_CONFIG_DIR=" + fakeListingHangConfigDir) {
		hangForever()
		return
	}
	if recordPath != "" {
		recordListingSpawn(recordPath)
	}
	scanner := bufio.NewScanner(os.Stdin)
	for scanner.Scan() {
		if listingAnswer(scanner.Text()) {
			break
		}
	}
	hangUntilStdinHUP()
}

// recordListingSpawn writes the listing process's argv and working directory
// to path (FUG-125).
func recordListingSpawn(path string) {
	cwd, err := os.Getwd()
	if err != nil {
		os.Exit(2)
	}
	doc, err := json.Marshal(map[string]any{"argv": os.Args, "cwd": cwd})
	if err != nil {
		os.Exit(2)
	}
	if wErr := os.WriteFile(filepath.Clean(path), doc, 0o600); wErr != nil {
		os.Exit(2)
	}
}

// listingAnswer answers one stdin line when it is the initialize control
// request, reporting whether the response went out: the measured models
// shape (alias entries plus concrete ids, "default" first), or the CLI's
// error shape for the error sentinel.
func listingAnswer(line string) bool {
	if !strings.Contains(line, `"subtype":"initialize"`) {
		return false
	}
	if envHasPrefix("CLAUDE_CONFIG_DIR=" + fakeListingErrorConfigDir) {
		writeOut(fmt.Sprintf(`{"type":"control_response","response":{"subtype":"error","request_id":%q,"error":"initialize refused by the fake CLI"}}`+"\n", controlRequestID(line)))
		return true
	}
	writeOut(fmt.Sprintf(`{"type":"control_response","response":{"subtype":"success","request_id":%q,"response":{`+
		`"commands":["clear"],"models":[`+
		`{"value":"default","resolvedModel":"claude-opus-5-5","displayName":"Default model","description":"d","supportsEffort":true,"supportedEffortLevels":["high"],"supportsAdaptiveThinking":true,"supportsAutoMode":true,"supportsFastMode":true,"supportsThinkingOff":false},`+
		`{"value":"claude-sonnet-5","resolvedModel":"claude-sonnet-5","displayName":"Sonnet","description":"d","supportsEffort":true,"supportedEffortLevels":["high","medium","ultra","high"],"supportsAdaptiveThinking":true,"supportsAutoMode":true,"supportsThinkingOff":true},`+
		`{"value":"claude-haiku-4-5-20251001","resolvedModel":"claude-haiku-4-5-20251001","displayName":"Haiku","description":"d","supportsThinkingOff":true},`+
		`{"value":"claude-noeffort","displayName":"No effort","supportsEffort":false}`+
		`],"account":{"apiProvider":"firstParty"},"pid":42}}}`+"\n", controlRequestID(line)))
	return true
}

func handleFakeClaudeLine(line string) {
	if strings.Contains(line, `"subtype":"interrupt"`) {
		if envHasPrefix("CLAUDE_CONFIG_DIR=" + fakeIgnoreInterruptConfigDir) {
			hangForever()
			os.Exit(0)
		}
		writeOut(`{"type":"control_response","response":{"subtype":"success","request_id":"req-interrupt"}}` + "\n")
		writeOut(`{"type":"user","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user]"}]},"session_id":"uuid-fake"}` + "\n")
		writeOut(`{"type":"result","subtype":"error_during_execution","is_error":true,"result":"[Request interrupted by user]","session_id":"uuid-fake"}` + "\n")
		return
	}
	if strings.Contains(line, `"type":"user"`) {
		if strings.Contains(line, "interrupt-me") {
			writeOut(`{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"working..."}]},"session_id":"uuid-fake"}` + "\n")
			return
		}
		if strings.Contains(line, "steer-me") {
			writeOut(`{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"waiting steer..."}]},"session_id":"uuid-fake"}` + "\n")
			return
		}
		writeOut(`{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"fake reply"}]},"session_id":"uuid-fake"}` + "\n")
		writeOut(`{"type":"result","subtype":"success","is_error":false,"result":"fake reply","session_id":"uuid-fake"}` + "\n")
	}
}

func replayFixturePath(prefix string) string {
	target := "CLAUDE_CONFIG_DIR=" + prefix + ":"
	for _, entry := range os.Environ() {
		if strings.HasPrefix(entry, target) {
			return strings.TrimPrefix(entry, target)
		}
	}
	return ""
}

func writeFixtureSlice(lines []string, start, end int) {
	for i := start; i < end && i < len(lines); i++ {
		writeOut(lines[i] + "\n")
	}
}

// scanSteerUUID returns the uuid of the next user message on stdin; control
// requests the adapter writes in between (a title request after the first
// prompt, FUG-215) are skipped.
func scanSteerUUID(scanner *bufio.Scanner) string {
	for scanner.Scan() {
		var msg struct {
			Type string `json:"type"`
			UUID string `json:"uuid"`
		}
		if json.Unmarshal(scanner.Bytes(), &msg) == nil && msg.Type == roleUser {
			return msg.UUID
		}
	}
	return ""
}

func emitRemainingFixture(lines []string, start int, steerUUID string) {
	for i := start; i < len(lines); i++ {
		line := lines[i]
		if steerUUID != "" && strings.Contains(line, "uuid-0032") {
			line = strings.ReplaceAll(line, "uuid-0032", steerUUID)
		}
		writeOut(line + "\n")
	}
}

// scanUserSend reads stdin up to and including the next user message. The
// adapter writes the initialize control request before the first send
// (FUG-123), so the line before a send may be a control request.
func scanUserSend(scanner *bufio.Scanner) bool {
	for scanner.Scan() {
		if strings.Contains(scanner.Text(), `"type":"user"`) {
			return true
		}
	}
	return false
}

func runReplaySteerFixture() {
	fixturePath := replayFixturePath(fakeReplaySteerFixtureConfigDir)
	if fixturePath == "" {
		os.Exit(1)
	}
	raw, err := os.ReadFile(filepath.Clean(fixturePath))
	if err != nil {
		os.Exit(1)
	}
	lines := strings.Split(strings.TrimSpace(string(raw)), "\n")
	writeFixtureSlice(lines, 0, 11)

	scanner := bufio.NewScanner(os.Stdin)
	if !scanUserSend(scanner) {
		os.Exit(1)
	}
	writeFixtureSlice(lines, 11, 22)

	steerUUID := scanSteerUUID(scanner)
	emitRemainingFixture(lines, 22, steerUUID)
	awaitStdinClose(scanner)
	os.Exit(0)
}

// awaitStdinClose keeps a replay fixture alive, like a live CLI, until the
// session closes stdin. Exiting right after the replay closed the session when
// the reader saw EOF, and the tests that assert the session is ready after the
// replay raced that close; they lost whenever the process exited first, which
// the race detector's slowdown hid.
func awaitStdinClose(scanner *bufio.Scanner) {
	for scanner.Scan() {
		// Only the close matters.
	}
}

func runReplayLateSteerAbsorbedFixture() {
	fixturePath := replayFixturePath(fakeReplayLateSteerAbsorbedConfigDir)
	if fixturePath == "" {
		os.Exit(1)
	}
	raw, err := os.ReadFile(filepath.Clean(fixturePath))
	if err != nil {
		os.Exit(1)
	}
	lines := strings.Split(strings.TrimSpace(string(raw)), "\n")
	writeFixtureSlice(lines, 0, 11)

	scanner := bufio.NewScanner(os.Stdin)
	if !scanUserSend(scanner) {
		os.Exit(1)
	}
	writeFixtureSlice(lines, 11, 21)

	steerUUID := scanSteerUUID(scanner)
	writeFixtureSlice(lines, 21, 23)

	sendUUID := scanSteerUUID(scanner)
	emitLateSteerAbsorbed(lines, steerUUID, sendUUID)
	awaitStdinClose(scanner)
	os.Exit(0)
}

func emitLateSteerAbsorbed(lines []string, steerUUID, sendUUID string) {
	for i := 23; i < 28 && i < len(lines); i++ {
		line := lines[i]
		if steerUUID != "" && strings.Contains(line, "uuid-0029") {
			line = strings.ReplaceAll(line, "uuid-0029", steerUUID)
		}
		writeOut(line + "\n")
	}
	echoT2 := fmt.Sprintf(`{"type":"user","message":{"role":"user","content":[{"type":"text","text":"send-t2"}]},"session_id":"uuid-0002","uuid":%q,"isReplay":true}`, sendUUID)
	writeOut(echoT2 + "\n")
	for i := 28; i < len(lines); i++ {
		line := lines[i]
		if steerUUID != "" && strings.Contains(line, "uuid-0029") {
			line = strings.ReplaceAll(line, "uuid-0029", steerUUID)
		}
		writeOut(line + "\n")
	}
}

func fakeClaudeExe(t *testing.T) string {
	t.Helper()
	exe, err := os.Executable()
	if err != nil {
		t.Fatalf("os.Executable: %v", err)
	}
	return exe
}

// runReplayResumeFixture plays a resumed session: after the first prompt it
// answers with the resume half of the subagent-resume fixture (the lead calls
// SendMessage, the subagent runs again) and exits.
func runReplayResumeFixture() {
	fixturePath := replayFixturePath(fakeReplayResumeConfigDir)
	if fixturePath == "" {
		os.Exit(1)
	}
	raw, err := os.ReadFile(filepath.Clean(fixturePath))
	if err != nil {
		os.Exit(1)
	}
	lines := strings.Split(strings.TrimSpace(string(raw)), "\n")
	writeOut(fakeInitJSON())
	scanner := bufio.NewScanner(os.Stdin)
	if !scanUserSend(scanner) {
		os.Exit(1)
	}
	writeFixtureSlice(lines, resumeLineSendCall, len(lines))
	os.Exit(0)
}
