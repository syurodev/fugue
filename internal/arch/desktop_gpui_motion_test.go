package arch

import (
	"regexp"
	"slices"
	"strconv"
	"strings"
	"testing"
)

// Rule 10 of the GPUI client (FUG-571): animations are built in ui-kit only, so every one goes through a
// helper that honours reduced motion, with one set of timings. The Kit's own components animate by
// themselves and need no call here.

// gpuiKitMotionNames are the names of gpui_base and gpui_component that build or drive an animation. The
// reduced-motion preference (ReduceMotionPreference and its setters) is not one of them.
const gpuiKitMotionNames = `(animation|motion|transition\w*|spring|animate_keyframes|Transition\w*|Spring\w*|Presence\w*` +
	`|Sequence\w*|Keyframes?\w*|Timing\w*|Stagger\w*|MotionReveal|Easing|EffectTransition)`

var (
	// An animation value, a call that wraps an element in one, a frame request (a loop drawn by hand knows
	// nothing of reduced motion), or a spring or transition of gpui or its Kit. Matched on a line with its
	// string literals and trailing comment removed.
	gpuiMotionCall = regexp.MustCompile(`\bAnimation\s*(::\s*new\b|\{)` +
		`|\.with_(animations?|spring\w*|transition)\s*(\(|::\s*<)` +
		`|\b(request_animation_frame|on_next_frame)\b` +
		`|\b(AnimationExt|SpringAnimation|SpringConfig|EffectTransition|MotionReveal)\b` +
		`|\b(Spring|Transition)::new\b` +
		`|\banimate_keyframes\b` +
		`|\bgpui_(base|component)\s*::\s*` + gpuiKitMotionNames + `\b`)
	// A `use` that brings gpui's animation types or the Kit's motion in, flat or grouped, renamed or not. A
	// glob of a Kit crate or a new name for one is refused too: what follows it could not be told apart.
	gpuiMotionImport = regexp.MustCompile(`^` + gpuiVisibility + `use\s+(::)?` +
		`(gpui\b.*\b(Animation|AnimationExt|SpringAnimation|SpringConfig)\b` +
		`|gpui_(base|component)\b.*(\b` + gpuiKitMotionNames + `\b|\*|\bself\s+as\b)` +
		`|gpui_(base|component)\s+as\b)`)
)

// gpuiMotionViolations is rule 10.
func gpuiMotionViolations(r repo) ([]string, error) {
	files, err := gpuiRustFiles(r)
	if err != nil {
		return nil, err
	}
	var out []string
	for _, f := range files {
		if strings.HasPrefix(f, gpuiKitDir) {
			continue
		}
		src, err := r.read(f)
		if err != nil {
			return nil, err
		}
		for _, line := range gpuiFlaggedLines(src, gpuiMotionCall, gpuiMotionImport) {
			out = append(out, f+":"+strconv.Itoa(line)+": an animation built outside crates/ui-kit/; use a helper of ui-kit's motion.rs")
		}
	}
	return out, nil
}

// gpuiMotionFixtureLines are the lines of the gpui-motion-bad fixture that rule 10 flags. Its other lines (a
// comment, a string, the ui-kit helper, the reduced-motion preference) must pass.
func gpuiMotionFixtureLines() []int {
	return []int{
		2, 3, 6, 7, 8, 9, 10, 11, 12, 13, 14, // imports
		18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, // calls
	}
}

func gpuiMotionWant(file string) []string {
	want := make([]string, 0, len(gpuiMotionFixtureLines()))
	for _, n := range gpuiMotionFixtureLines() {
		want = append(want, file+strconv.Itoa(n)+": an animation built outside crates/ui-kit/")
	}
	return want
}

// TestGPUIMotionRuleIsExact pins what rule 10 flags and what it allows, line by line.
func TestGPUIMotionRuleIsExact(t *testing.T) {
	t.Parallel()
	src, err := fixture("gpui-motion-bad").read("desktop-gpui/crates/fugue-modules/session/src/view.rs")
	if err != nil {
		t.Fatal(err)
	}
	if got := gpuiFlaggedLines(src, gpuiMotionCall, gpuiMotionImport); !slices.Equal(got, gpuiMotionFixtureLines()) {
		t.Errorf("rule 10 flagged lines %v, want %v", got, gpuiMotionFixtureLines())
	}
}
