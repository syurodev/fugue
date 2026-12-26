package arch

import (
	"regexp"
	"slices"
	"strconv"
	"strings"
)

// coreSpawnHome makes every child of the Rust host: the one place that gives
// it the open file limit the host was started with (FUG-659).
const coreSpawnHome = coreCratesDir + corePlatform + "/src/nofile.rs"

// coreCommandMade matches a call or a function value of Command::new, and an
// import or a type alias that renames Command so that the first would not be
// seen.
var coreCommandMade = regexp.MustCompile(`\bCommand::new\b|\bCommand as\b|=\s*(\w+::)*process::Command\b`)

// coreRustSpawnViolations keeps children made outside tests in coreSpawnHome.
func coreRustSpawnViolations(r repo) ([]string, error) {
	files, err := coreRustFiles(r)
	if err != nil {
		return nil, err
	}
	var out []string
	for _, f := range files {
		if f == coreSpawnHome {
			continue
		}
		src, err := r.read(f)
		if err != nil {
			return nil, err
		}
		scope := coreTestScope{isTestFile: strings.Contains(f, "/tests/")}
		for i, raw := range strings.Split(src, "\n") {
			code := gpuiCodeOnly(raw)
			if scope.step(code) || !coreCommandMade.MatchString(code) {
				continue
			}
			out = append(out, f+":"+strconv.Itoa(i+1)+": a child is made by nofile::command, not Command::new outside "+coreSpawnHome)
		}
	}
	slices.Sort(out)
	return out, nil
}
