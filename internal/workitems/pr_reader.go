package workitems

import (
	"context"
	"encoding/json"
	"errors"
	"strings"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

const ghPRJSONFields = "number,title,url,state,isDraft,headRefName,reviewDecision,statusCheckRollup,updatedAt"

// ErrGHNotGitHubRepo indicates a workspace root has no GitHub remote or is not a git repo.
var ErrGHNotGitHubRepo = errors.New("root is not a GitHub repository")

// GHPRReader queries pull requests and auth state through a GHRunner.
type GHPRReader struct {
	runner GHRunner
}

// NewGHPRReader constructs a GHPRReader backed by runner.
func NewGHPRReader(runner GHRunner) *GHPRReader {
	return &GHPRReader{runner: runner}
}

// Available reports whether the underlying gh CLI binary is present.
func (r *GHPRReader) Available() bool {
	return r != nil && r.runner != nil && r.runner.Available()
}

// AuthStatus runs `gh auth status` in cwd and classifies gh_missing / gh_logged_out / ok.
func (r *GHPRReader) AuthStatus(ctx context.Context, cwd string) (PRReaderState, error) {
	if !r.Available() {
		return PRReaderStateGHMissing, nil
	}
	res, err := r.runner.Run(ctx, cwd, "auth", "status")
	if err != nil {
		return PRReaderStateOK, errcode.Wrap(errcode.CodeOf(err), "check gh auth status", err)
	}
	if res.Ran && res.ExitCode != 0 {
		return PRReaderStateGHLoggedOut, nil
	}
	return PRReaderStateOK, nil
}

// ListPRsByBranch queries PRs whose head branch matches branch after validating
// the ref name before any subprocess execution.
func (r *GHPRReader) ListPRsByBranch(ctx context.Context, cwd, branch string) ([]PullRequest, error) {
	if err := ValidateGitBranchRef(branch); err != nil {
		return nil, err
	}
	return r.runPRListQuery(ctx, cwd, "--head="+branch)
}

// ListPRsByKey queries PRs whose title contains key after validating that key
// is a Jira key or local board key before any subprocess execution.
func (r *GHPRReader) ListPRsByKey(ctx context.Context, cwd, key string) ([]PullRequest, error) {
	if err := ValidateWorkItemQueryKey(key); err != nil {
		return nil, err
	}
	return r.runPRListQuery(ctx, cwd, "--search="+key+" in:title")
}

func (r *GHPRReader) runPRListQuery(ctx context.Context, cwd, filterFlag string) ([]PullRequest, error) {
	if !r.Available() {
		return nil, errcode.New(errcode.NotFound, "gh binary not found")
	}
	res, err := r.runner.Run(
		ctx, cwd,
		"pr", "list", "--state=all", filterFlag, "--json="+ghPRJSONFields,
	)
	if err != nil {
		return nil, errcode.Wrap(errcode.CodeOf(err), "run gh pr list", err)
	}
	if !res.Ran {
		return nil, errcode.New(errcode.Internal, "gh pr list did not complete cleanly")
	}
	if res.ExitCode != 0 {
		if isNonGitHubRepoStderr(res.Stderr) {
			return nil, ErrGHNotGitHubRepo
		}
		return nil, errcode.New(errcode.Unavailable, "gh pr list exited non-zero")
	}
	return ParseGHPRList(res.Stdout)
}

func isNonGitHubRepoStderr(stderr []byte) bool {
	msg := strings.ToLower(string(stderr))
	return strings.Contains(msg, "not a git repository") ||
		strings.Contains(msg, "none of the git remotes configured for this repository point to a known github host") ||
		strings.Contains(msg, "no git remotes") ||
		strings.Contains(msg, "could not determine base repository")
}

type ghPRWire struct {
	Number            int               `json:"number"`
	Title             string            `json:"title"`
	URL               string            `json:"url"`
	State             string            `json:"state"`
	IsDraft           bool              `json:"isDraft"`
	HeadRefName       string            `json:"headRefName"`
	ReviewDecision    string            `json:"reviewDecision"`
	StatusCheckRollup []ghCheckRollupEl `json:"statusCheckRollup"`
	UpdatedAt         string            `json:"updatedAt"`
}

type ghCheckRollupEl struct {
	TypeName   string `json:"__typename"`
	Status     string `json:"status"`
	Conclusion string `json:"conclusion"`
	State      string `json:"state"`
}

// ParseGHPRList decodes the JSON array produced by `gh pr list --json ...`.
// Malformed JSON returns a typed error without echoing untrusted output.
func ParseGHPRList(data []byte) ([]PullRequest, error) {
	var raw []ghPRWire
	if err := json.Unmarshal(data, &raw); err != nil {
		return nil, errcode.New(errcode.Internal, "malformed gh pr list JSON")
	}
	out := make([]PullRequest, 0, len(raw))
	for i := range raw {
		item := &raw[i]
		repo, _ := ParseRepoFromPRURL(item.URL)
		var updatedAt time.Time
		if parsed, parseErr := time.Parse(time.RFC3339, strings.TrimSpace(item.UpdatedAt)); parseErr == nil {
			updatedAt = parsed.UTC()
		}
		out = append(out, PullRequest{
			Repo:           repo,
			Number:         item.Number,
			URL:            strings.TrimSpace(item.URL),
			Title:          item.Title,
			State:          strings.ToLower(strings.TrimSpace(item.State)),
			Draft:          item.IsDraft,
			HeadRefName:    item.HeadRefName,
			ReviewDecision: strings.ToLower(strings.TrimSpace(item.ReviewDecision)),
			CombinedCI:     computeCombinedCI(item.StatusCheckRollup),
			UpdatedAt:      updatedAt.UTC(),
		})
	}
	return out, nil
}

func computeCombinedCI(checks []ghCheckRollupEl) CombinedCI {
	if len(checks) == 0 {
		return CombinedCINone
	}
	pending := false
	for i := range checks {
		switch classifyCheckState(&checks[i]) {
		case CombinedCIFailure:
			return CombinedCIFailure
		case CombinedCIPending:
			pending = true
		case CombinedCINone, CombinedCISuccess:
		}
	}
	if pending {
		return CombinedCIPending
	}
	return CombinedCISuccess
}

func classifyCheckState(c *ghCheckRollupEl) CombinedCI {
	state := strings.ToUpper(strings.TrimSpace(c.State))
	conclusion := strings.ToUpper(strings.TrimSpace(c.Conclusion))
	status := strings.ToUpper(strings.TrimSpace(c.Status))
	if c.TypeName == "StatusContext" || (conclusion == "" && status == "" && state != "") {
		return classifyStatusContext(state)
	}
	return classifyCheckRun(status, conclusion)
}

func classifyStatusContext(state string) CombinedCI {
	switch state {
	case "FAILURE", "ERROR":
		return CombinedCIFailure
	case "SUCCESS":
		return CombinedCISuccess
	default:
		return CombinedCIPending
	}
}

func classifyCheckRun(status, conclusion string) CombinedCI {
	switch conclusion {
	case "FAILURE", "TIMED_OUT", "CANCELLED", "ACTION_REQUIRED", "STARTUP_FAILURE", "STALE":
		return CombinedCIFailure
	case "SUCCESS", "NEUTRAL", "SKIPPED":
		if status == "" || status == "COMPLETED" {
			return CombinedCISuccess
		}
		return CombinedCIPending
	default:
		return CombinedCIPending
	}
}
