package vendor

import (
	"fmt"
	"regexp"
	"strconv"
	"strings"
)

// versionPattern matches a numeric major.minor.patch with an optional
// pre-release suffix, the shapes `claude --version` and `codex --version` print.
var versionPattern = regexp.MustCompile(`^(\d+)\.(\d+)\.(\d+)(?:-[0-9A-Za-z.-]+)?$`)

// Version is the numeric part of a vendor CLI version.
type Version struct {
	Major, Minor, Patch int
}

// ParseVersion reads the numeric version out of strings like
// "2.1.319 (Claude Code)", "codex-cli 0.167.0", or a bare "2.1.319-beta.1".
func ParseVersion(s string) (Version, bool) {
	fields := strings.Fields(strings.TrimSpace(s))
	if len(fields) == 0 {
		return Version{}, false
	}
	token := fields[0]
	if !versionPattern.MatchString(token) && len(fields) >= 2 && strings.HasSuffix(fields[0], "-cli") {
		token = fields[1]
	}
	m := versionPattern.FindStringSubmatch(token)
	if m == nil {
		return Version{}, false
	}
	nums := make([]int, 3)
	for i, digits := range m[1:] {
		n, err := strconv.Atoi(digits)
		if err != nil {
			return Version{}, false
		}
		nums[i] = n
	}
	return Version{Major: nums[0], Minor: nums[1], Patch: nums[2]}, true
}

// FormatVersion renders the numeric version out of a CLI's version output as
// "major.minor.patch", or "" when the output has no recognizable version. The
// probe shows and logs it; no version decides whether the CLI may run.
func FormatVersion(output string) string {
	v, ok := ParseVersion(output)
	if !ok {
		return ""
	}
	return fmt.Sprintf("%d.%d.%d", v.Major, v.Minor, v.Patch)
}
