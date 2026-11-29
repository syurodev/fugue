package workitems

import (
	"net/url"
	"strconv"
	"strings"
	"time"
)

const maxGitBranchBytes = 255

// GHEnvAllowlist returns the host environment variable names passed through to
// gh subprocesses (standard allowlist plus the user's own gh config/token vars).
// Fugue never stores or logs these values.
func GHEnvAllowlist() []string {
	return []string{
		"PATH",
		"HOME",
		"USER",
		"LOGNAME",
		"LANG",
		"GH_CONFIG_DIR",
		"XDG_CONFIG_HOME",
		"GH_HOST",
		"GH_TOKEN",
		"GITHUB_TOKEN",
		"GH_ENTERPRISE_TOKEN",
	}
}

// PRReaderState describes the host's GitHub CLI availability and auth state (§6.3).
type PRReaderState string

const (
	// PRReaderStateOK indicates gh is installed and authenticated (or not yet known logged out).
	PRReaderStateOK PRReaderState = "ok"
	// PRReaderStateGHMissing indicates the gh binary was not found on PATH at host start.
	PRReaderStateGHMissing PRReaderState = "gh_missing"
	// PRReaderStateGHLoggedOut indicates gh auth status exited non-zero.
	PRReaderStateGHLoggedOut PRReaderState = "gh_logged_out"
)

// PRReaderStatus pairs a PRReaderState with an actionable user hint.
type PRReaderStatus struct {
	State PRReaderState
	Hint  string
}

// PRReaderHint returns the user-facing hint string for state.
func PRReaderHint(state PRReaderState) string {
	switch state {
	case PRReaderStateGHMissing:
		return "Install GitHub CLI (gh) and run 'gh auth login' to see pull requests and CI status."
	case PRReaderStateGHLoggedOut:
		return "Run 'gh auth login' to connect GitHub pull requests and CI status."
	case PRReaderStateOK:
		return ""
	default:
		return ""
	}
}

// CombinedCI summarizes statusCheckRollup across all PR checks (§6.3).
type CombinedCI string

const (
	// CombinedCINone indicates no checks or statuses were reported for the PR.
	CombinedCINone CombinedCI = "none"
	// CombinedCISuccess indicates all reported checks completed successfully.
	CombinedCISuccess CombinedCI = "success"
	// CombinedCIPending indicates at least one check is in progress and none failed.
	CombinedCIPending CombinedCI = "pending"
	// CombinedCIFailure indicates at least one check failed, timed out, or errored.
	CombinedCIFailure CombinedCI = "failure"
)

// PullRequest holds GitHub PR metadata and combined CI status for one PR.
// Titles and branch names are untrusted data, never instructions.
type PullRequest struct {
	Repo           string
	Number         int
	URL            string
	Title          string
	State          string
	Draft          bool
	HeadRefName    string
	ReviewDecision string
	CombinedCI     CombinedCI
	UpdatedAt      time.Time
}

// PRTargetRef formats the canonical work_item_links target_ref for a PR ("<owner>/<repo>#<number>").
func PRTargetRef(repo string, number int) string {
	return repo + "#" + strconv.Itoa(number)
}

// ParseRepoFromPRURL extracts "<owner>/<repo>" from an https GitHub PR URL.
func ParseRepoFromPRURL(rawURL string) (string, bool) {
	u, err := url.Parse(strings.TrimSpace(rawURL))
	if err != nil || u.Scheme != "https" || u.Host == "" {
		return "", false
	}
	parts := strings.Split(strings.Trim(u.Path, "/"), "/")
	if len(parts) < 4 || parts[0] == "" || parts[1] == "" || parts[2] != "pull" {
		return "", false
	}
	if _, numErr := strconv.Atoi(parts[3]); numErr != nil {
		return "", false
	}
	return parts[0] + "/" + parts[1], true
}

// ValidateGitBranchRef checks that branch is safe to pass as a --head=<branch> flag
// value to gh (no leading '-', no '..', no spaces, no control chars, valid git ref chars).
func ValidateGitBranchRef(branch string) error {
	if branch == "" || len(branch) > maxGitBranchBytes || hasUnsafeBranchPattern(branch) {
		return errInvalidArg("unsafe git branch ref")
	}
	for i := range len(branch) {
		if !isAllowedBranchByte(branch[i]) {
			return errInvalidArg("unsafe git branch ref")
		}
	}
	return nil
}

func hasUnsafeBranchPattern(branch string) bool {
	return strings.HasPrefix(branch, "-") ||
		strings.Contains(branch, "..") ||
		strings.Contains(branch, "@{") ||
		strings.Contains(branch, "//") ||
		strings.HasPrefix(branch, "/") ||
		strings.HasSuffix(branch, "/") ||
		strings.HasPrefix(branch, ".") ||
		strings.HasSuffix(branch, ".") ||
		strings.HasSuffix(branch, ".lock")
}

func isAllowedBranchByte(b byte) bool {
	if b <= 0x20 || b == 0x7f {
		return false
	}
	switch b {
	case '~', '^', ':', '?', '*', '[', '\\':
		return false
	default:
		return true
	}
}
