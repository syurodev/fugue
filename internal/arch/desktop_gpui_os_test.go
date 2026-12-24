package arch

import (
	"regexp"
	"strconv"
	"strings"
	"testing"
)

// The OS rule of the GPUI client (FUG-452): file dialogs, reveal, open and the clipboard go through ui-kit,
// which holds the path checks and asks for the host's approval before a file opens. fugue-store may not depend
// on ui-kit, so it is not checked. open_url is not listed: each link keeps its own check.
var gpuiOSCall = regexp.MustCompile(`(\.|\bApp::)(prompt_for_paths|prompt_for_new_path|reveal_path|open_with_system` +
	`|write_to_clipboard|read_from_clipboard(_async)?|write_to_primary|read_from_primary)\b`)

func gpuiOSViolations(r repo) ([]string, error) {
	return gpuiLineRule(r,
		func(f string) bool {
			return !strings.HasPrefix(f, gpuiCratesDir+gpuiModulesDir) && !strings.HasPrefix(f, gpuiCratesDir+gpuiApp+"/")
		},
		func(line string) bool { return gpuiOSCall.MatchString(gpuiCodeOnly(line)) },
		"a gpui file dialog, reveal, open or clipboard call; use the ui-kit helpers")
}

func TestGPUIOSCalls(t *testing.T) {
	t.Parallel()
	app := "crates/fugue-app/src/main.rs:"
	module := "crates/fugue-modules/session/src/view.rs:"
	message := ": a gpui file dialog, reveal, open or clipboard call"
	var want []string
	for line := 1; line <= 3; line++ {
		want = append(want, module+strconv.Itoa(line)+message)
	}
	want = append(want, app+"1"+message)
	runGPUIRule(t, gpuiRule{"OS calls go through ui-kit", gpuiOSViolations, "gpui-os-bad", want})
}
