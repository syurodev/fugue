package arch

import (
	"regexp"
	"strconv"
	"strings"
	"testing"
)

// The text-size rule of the GPUI client (FUG-572): every size a view draws goes through the ui-kit scale
// (ui_kit::px, design pixels), so the whole interface follows Zoom In and Zoom Out. gpui's own px is a fixed
// screen length: a view that takes it draws text, controls or gaps that stay small at 200 percent. Window
// geometry uses ui_kit::screen_px.

var (
	// gpui's px by its path, called or passed as a function.
	gpuiRawPxPath = regexp.MustCompile(`\bgpui::px\b`)
	// A `use` of gpui's px, flat or grouped, or a glob that brings it in.
	gpuiRawPxImport = regexp.MustCompile(`^(pub\s+)?use\s+gpui::(px\b|\*|\{(.*[,{\s])?(px\b|\*))`)
)

// gpuiPxLines returns the 1-based lines of src that take gpui's px. A `use` statement is read whole, from its
// first line to its `;`; its line is the first one.
func gpuiPxLines(src string) []int {
	var out []int
	var stmt strings.Builder
	start := 0
	for i, raw := range strings.Split(src, "\n") {
		line := gpuiCodeOnly(raw)
		trimmed := strings.TrimSpace(line)
		if stmt.Len() == 0 && gpuiIsUse(trimmed) {
			start = i + 1
		}
		if stmt.Len() == 0 && start != i+1 {
			if gpuiRawPxPath.MatchString(line) {
				out = append(out, i+1)
			}
			continue
		}
		stmt.WriteString(" " + trimmed)
		if strings.HasSuffix(trimmed, ";") {
			if gpuiRawPxImport.MatchString(strings.TrimSpace(stmt.String())) {
				out = append(out, start)
			}
			stmt.Reset()
		}
	}
	return out
}

// gpuiScaledSizeViolations is rule 10: the crates that draw views (the modules and the app) never use gpui's px.
func gpuiScaledSizeViolations(r repo) ([]string, error) {
	files, err := gpuiRustFiles(r)
	if err != nil {
		return nil, err
	}
	var out []string
	for _, f := range files {
		if !strings.HasPrefix(f, gpuiCratesDir+gpuiModulesDir) && !strings.HasPrefix(f, gpuiCratesDir+gpuiApp+"/") {
			continue
		}
		src, err := r.read(f)
		if err != nil {
			return nil, err
		}
		for _, line := range gpuiPxLines(src) {
			out = append(out, f+":"+strconv.Itoa(line)+": gpui's px does not follow the text size; use ui_kit::px (ui_kit::screen_px for window geometry)")
		}
	}
	return out, nil
}

func TestGPUIScaledSizes(t *testing.T) {
	t.Parallel()
	const message = ": gpui's px does not follow the text size"
	app := "crates/fugue-app/src/main.rs:"
	module := "crates/fugue-modules/session/src/view.rs:"
	runGPUIRule(t, gpuiRule{"sizes follow the text size", gpuiScaledSizeViolations, "gpui-px-bad", []string{
		app + "2" + message,
		app + "3" + message,
		module + "1" + message,
		module + "2" + message,
		module + "9" + message,
		module + "10" + message,
	}})
}
