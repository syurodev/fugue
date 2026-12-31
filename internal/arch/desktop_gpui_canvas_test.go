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
	gpuiAfterDraw  = regexp.MustCompile(`\b(defer|defer_in|on_next_frame|on_mouse_event|spawn|spawn_in|listener)\s*\(`)
	gpuiNotifyCall = regexp.MustCompile(`\bnotify\s*\(`)
	// A bare name between commas; the comma after it is left for the next one.
	gpuiBareArgument = regexp.MustCompile(`[(,]\s*([a-z_]\w*)\s*`)
	gpuiClosureHead  = regexp.MustCompile(`\|[^|]*\|`)
	gpuiCharLiteral  = regexp.MustCompile(`'(?:\\.|[^'\\])'`)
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

// gpuiBlank writes spaces over what re finds, so that every offset stays.
func gpuiBlank(re *regexp.Regexp, src string) string {
	return re.ReplaceAllStringFunc(src, func(found string) string { return strings.Repeat(" ", len(found)) })
}

// gpuiNamed are the names given as a whole argument in the call src[open:end], not those of a closure's head.
func gpuiNamed(src string, open, end int) []string {
	call := gpuiBlank(gpuiClosureHead, src[open:end])
	var out []string
	for _, at := range gpuiBareArgument.FindAllStringSubmatchIndex(call, -1) {
		if rest := call[at[1]:]; strings.HasPrefix(rest, ",") || strings.HasPrefix(rest, ")") {
			out = append(out, call[at[2]:at[3]])
		}
	}
	return out
}

// gpuiBound is the statement of the last `let name =` in src before the offset, from its value on.
func gpuiBound(src, name string, before int) (from, to int, ok bool) {
	bound := regexp.MustCompile(`\blet\s+(?:mut\s+)?`+name+`\s*=`).FindAllStringIndex(src[:before], -1)
	if len(bound) == 0 {
		return 0, 0, false
	}
	from = bound[len(bound)-1][1]
	return from, gpuiStatement(src, from), true
}

// gpuiNotifiesDrawn are the offsets in src[from:to] of a notify that runs during the draw.
func gpuiNotifiesDrawn(src string, from, to int) []int {
	part := src[from:to]
	body := []byte(part)
	blank := func(from, to int) {
		for i := from; i < to; i++ {
			body[i] = ' '
		}
	}
	for _, call := range gpuiAfterDraw.FindAllStringIndex(part, -1) {
		end := gpuiCloses(part, call[1]-1)
		blank(call[1], end)
		for _, name := range gpuiNamed(part, call[1]-1, end+1) {
			if first, last, ok := gpuiBound(part, name, call[0]); ok {
				blank(first, last)
			}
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
	code := gpuiBlank(gpuiCharLiteral, strings.Join(lines, "\n"))
	var found []int
	for _, call := range gpuiCanvasCall.FindAllStringIndex(code, -1) {
		end := gpuiCloses(code, call[1]-1) + 1
		found = append(found, gpuiNotifiesDrawn(code, call[0], end)...)
		for _, name := range gpuiNamed(code, call[1]-1, end) {
			if from, to, ok := gpuiBound(code, name, call[0]); ok {
				found = append(found, gpuiNotifiesDrawn(code, from, to)...)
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
	return []int{6, 10, 18, 44, 63}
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
