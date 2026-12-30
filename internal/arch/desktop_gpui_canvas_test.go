package arch

import (
	"regexp"
	"slices"
	"strconv"
	"strings"
	"testing"
)

// A notify made while a window is drawn asks for no frame, so what it was for waits until something else
// draws. A canvas closure runs during the draw: it notifies from a deferred call or an event handler.

var (
	gpuiCanvasCall = regexp.MustCompile(`\bcanvas\s*\(`)
	// Calls whose closure runs after the draw.
	gpuiAfterDraw    = regexp.MustCompile(`\b(defer|defer_in|on_next_frame|on_mouse_event|spawn|spawn_in|listener)\s*\(`)
	gpuiNotifyCall   = regexp.MustCompile(`\bnotify\s*\(`)
	gpuiBareArgument = regexp.MustCompile(`(?:\(|,)\s*([a-z_]\w*)\s*[,)]`)
)

// gpuiCloses is the index of the parenthesis that closes the one at open, or the end of src.
func gpuiCloses(src string, open int) int {
	depth := 0
	for i := open; i < len(src); i++ {
		switch src[i] {
		case '(':
			depth++
		case ')':
			if depth--; depth == 0 {
				return i
			}
		}
	}
	return len(src) - 1
}

// gpuiStatement is the end of the statement that starts at from.
func gpuiStatement(src string, from int) int {
	depth := 0
	for i := from; i < len(src); i++ {
		switch src[i] {
		case '(', '{', '[':
			depth++
		case ')', '}', ']':
			depth--
		case ';':
			if depth == 0 {
				return i
			}
		}
	}
	return len(src)
}

// gpuiNotifiesDrawn are the offsets in src[from:to] of a notify that runs during the draw.
func gpuiNotifiesDrawn(src string, from, to int) []int {
	body := []byte(src[from:to])
	for _, call := range gpuiAfterDraw.FindAllStringIndex(src[from:to], -1) {
		for i := call[1]; i < gpuiCloses(src[from:to], call[1]-1); i++ {
			body[i] = ' '
		}
	}
	calls := gpuiNotifyCall.FindAllIndex(body, -1)
	out := make([]int, 0, len(calls))
	for _, found := range calls {
		out = append(out, from+found[0])
	}
	return out
}

// gpuiCanvasLines are the lines of src that notify inside a closure given to canvas, written there or
// bound by a `let` above it.
func gpuiCanvasLines(src string) []int {
	lines := strings.Split(src, "\n")
	for i := range lines {
		lines[i] = gpuiCodeOnly(lines[i])
	}
	code := strings.Join(lines, "\n")
	var found []int
	for _, call := range gpuiCanvasCall.FindAllStringIndex(code, -1) {
		end := gpuiCloses(code, call[1]-1) + 1
		found = append(found, gpuiNotifiesDrawn(code, call[0], end)...)
		for _, arg := range gpuiBareArgument.FindAllStringSubmatch(code[call[1]-1:end], -1) {
			bound := regexp.MustCompile(`\blet\s+`+arg[1]+`\s*=`).FindAllStringIndex(code[:call[0]], -1)
			if len(bound) > 0 {
				from := bound[len(bound)-1][1]
				found = append(found, gpuiNotifiesDrawn(code, from, gpuiStatement(code, from))...)
			}
		}
	}
	out := make([]int, 0, len(found))
	for _, at := range found {
		out = append(out, strings.Count(code[:at], "\n")+1)
	}
	slices.Sort(out)
	return slices.Compact(out)
}

func gpuiCanvasViolations(r repo) ([]string, error) {
	files, err := gpuiRustFiles(r)
	if err != nil {
		return nil, err
	}
	var out []string
	for _, f := range files {
		src, err := r.read(f)
		if err != nil {
			return nil, err
		}
		for _, line := range gpuiCanvasLines(src) {
			out = append(out, f+":"+strconv.Itoa(line)+": a notify inside a canvas closure asks for no frame; defer it")
		}
	}
	return out, nil
}

// gpuiCanvasFixtureLines are the lines of the gpui-canvas-bad fixture that are flagged.
func gpuiCanvasFixtureLines() []int {
	return []int{6, 10, 18}
}

func gpuiCanvasWant(file string) []string {
	want := make([]string, 0, len(gpuiCanvasFixtureLines()))
	for _, n := range gpuiCanvasFixtureLines() {
		want = append(want, file+strconv.Itoa(n)+": a notify inside a canvas closure")
	}
	return want
}

// TestGPUICanvasRuleIsExact pins what the rule flags and what it allows, line by line.
func TestGPUICanvasRuleIsExact(t *testing.T) {
	t.Parallel()
	src, err := fixture("gpui-canvas-bad").read("desktop-gpui/crates/fugue-modules/session/src/view.rs")
	if err != nil {
		t.Fatal(err)
	}
	if got := gpuiCanvasLines(src); !slices.Equal(got, gpuiCanvasFixtureLines()) {
		t.Errorf("flagged lines %v, want %v", got, gpuiCanvasFixtureLines())
	}
}
