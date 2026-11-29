package workitems

import (
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/testutil"
)

func writeFakeGH(t *testing.T, scriptBody string) string {
	t.Helper()
	bin := filepath.Join(t.TempDir(), "gh")
	testutil.WriteExecutable(t, bin, []byte("#!/bin/sh\nset -eu\n"+scriptBody))
	return bin
}

func testGHEnv(t *testing.T) []string {
	t.Helper()
	pathVal := "/usr/bin:/bin"
	for _, kv := range os.Environ() {
		if p, ok := strings.CutPrefix(kv, "PATH="); ok {
			pathVal = p
			break
		}
	}
	return []string{
		"PATH=" + pathVal,
		"HOME=" + t.TempDir(),
	}
}

func TestTHE09GHReaderBranchAndRootListQueries(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	cwd := t.TempDir()
	script := `
case "$*" in
  *"auth status"*)
    exit 0
    ;;
  *"--head=feat/PROJ-123-retry"*)
    cat <<'EOF'
[{"number":128,"title":"feat(api): retry policy","url":"https://github.com/acme/backend/pull/128","state":"OPEN","isDraft":false,"headRefName":"feat/PROJ-123-retry","reviewDecision":"APPROVED","statusCheckRollup":[{"__typename":"CheckRun","status":"COMPLETED","conclusion":"SUCCESS"}],"updatedAt":"2026-11-29T10:00:00Z"}]
EOF
    ;;
  *"--limit=100"*)
    cat <<'EOF'
[{"number":129,"title":"PROJ-123 follow-up","url":"https://github.com/acme/backend/pull/129","state":"MERGED","isDraft":true,"headRefName":"chore/followup","reviewDecision":"","statusCheckRollup":[{"__typename":"CheckRun","status":"IN_PROGRESS","conclusion":""}],"updatedAt":"2026-11-29T11:00:00Z"}]
EOF
    ;;
  *)
    echo "unexpected args: $*" >&2
    exit 2
    ;;
esac
`
	bin := writeFakeGH(t, script)
	runner := NewExecGHRunner(bin, testGHEnv(t), 5*time.Second)
	reader := NewGHPRReader(runner)

	st, err := reader.AuthStatus(ctx, cwd)
	if err != nil || st != PRReaderStateOK {
		t.Fatalf("AuthStatus = (%q, %v), want (%q, nil)", st, err, PRReaderStateOK)
	}

	byBranch, err := reader.ListPRsByBranch(ctx, cwd, "feat/PROJ-123-retry")
	if err != nil {
		t.Fatalf("ListPRsByBranch: %v", err)
	}
	wantBranch := []PullRequest{{
		Repo:           "acme/backend",
		Number:         128,
		URL:            "https://github.com/acme/backend/pull/128",
		Title:          "feat(api): retry policy",
		State:          "open",
		Draft:          false,
		HeadRefName:    "feat/PROJ-123-retry",
		ReviewDecision: "approved",
		CombinedCI:     CombinedCISuccess,
		UpdatedAt:      time.Date(2026, 11, 29, 10, 0, 0, 0, time.UTC),
	}}
	if diff := cmp.Diff(wantBranch, byBranch); diff != "" {
		t.Fatalf("byBranch mismatch (-want +got):\n%s", diff)
	}

	rootPRs, err := reader.ListRootPRs(ctx, cwd)
	if err != nil {
		t.Fatalf("ListRootPRs: %v", err)
	}
	if len(rootPRs) != 1 || rootPRs[0].Number != 129 || rootPRs[0].CombinedCI != CombinedCIPending || !rootPRs[0].Draft {
		t.Fatalf("rootPRs = %+v", rootPRs)
	}
}

func TestTHE09GHReaderCombinedCI(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name string
		json string
		want CombinedCI
	}{
		{
			name: "none",
			json: `[{"number":1,"url":"https://github.com/o/r/pull/1","statusCheckRollup":[]}]`,
			want: CombinedCINone,
		},
		{
			name: "success",
			json: `[{"number":2,"url":"https://github.com/o/r/pull/2","statusCheckRollup":[{"__typename":"CheckRun","status":"COMPLETED","conclusion":"SUCCESS"},{"__typename":"StatusContext","state":"SUCCESS"}]}]`,
			want: CombinedCISuccess,
		},
		{
			name: "pending",
			json: `[{"number":3,"url":"https://github.com/o/r/pull/3","statusCheckRollup":[{"__typename":"CheckRun","status":"COMPLETED","conclusion":"SUCCESS"},{"__typename":"CheckRun","status":"IN_PROGRESS","conclusion":""}]}]`,
			want: CombinedCIPending,
		},
		{
			name: "failure beats pending",
			json: `[{"number":4,"url":"https://github.com/o/r/pull/4","statusCheckRollup":[{"__typename":"CheckRun","status":"IN_PROGRESS","conclusion":""},{"__typename":"StatusContext","state":"FAILURE"}]}]`,
			want: CombinedCIFailure,
		},
		{
			name: "timed_out check run",
			json: `[{"number":5,"url":"https://github.com/o/r/pull/5","statusCheckRollup":[{"__typename":"CheckRun","status":"COMPLETED","conclusion":"TIMED_OUT"}]}]`,
			want: CombinedCIFailure,
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			prs, err := ParseGHPRList([]byte(tc.json))
			if err != nil {
				t.Fatalf("ParseGHPRList: %v", err)
			}
			if len(prs) != 1 || prs[0].CombinedCI != tc.want {
				t.Fatalf("CombinedCI = %+v, want %q", prs, tc.want)
			}
		})
	}
}

func TestTHE09GHReaderMissingAndLoggedOut(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	cwd := t.TempDir()

	missingRunner := NewExecGHRunner(filepath.Join(t.TempDir(), "no-gh"), nil, 0)
	missingReader := NewGHPRReader(missingRunner)
	if missingReader.Available() {
		t.Fatal("missingReader.Available() = true, want false")
	}
	st, err := missingReader.AuthStatus(ctx, cwd)
	if err != nil || st != PRReaderStateGHMissing {
		t.Fatalf("missing AuthStatus = (%q, %v), want (%q, nil)", st, err, PRReaderStateGHMissing)
	}

	loggedOutBin := writeFakeGH(t, `
if [ "${1:-}" = "auth" ] && [ "${2:-}" = "status" ]; then
  echo "You are not logged into any GitHub hosts." >&2
  exit 1
fi
exit 0
`)
	loggedOutReader := NewGHPRReader(NewExecGHRunner(loggedOutBin, testGHEnv(t), 5*time.Second))
	st, err = loggedOutReader.AuthStatus(ctx, cwd)
	if err != nil || st != PRReaderStateGHLoggedOut {
		t.Fatalf("loggedOut AuthStatus = (%q, %v), want (%q, nil)", st, err, PRReaderStateGHLoggedOut)
	}
}

func TestTHE09GHReaderMissingFromPATH(t *testing.T) {
	t.Setenv("PATH", t.TempDir())
	runner := NewExecGHRunner("", nil, 0)
	if runner.Available() {
		t.Fatal("runner.Available() = true when gh absent from PATH")
	}
}

func TestTHE09GHReaderTimeoutMalformedAndNonGitHub(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	cwd := t.TempDir()

	t.Run("timeout", func(t *testing.T) {
		t.Parallel()
		slowBin := writeFakeGH(t, "sleep 5\n")
		reader := NewGHPRReader(NewExecGHRunner(slowBin, testGHEnv(t), 50*time.Millisecond))
		_, err := reader.ListRootPRs(ctx, cwd)
		if errcode.CodeOf(err) != errcode.DeadlineExceeded {
			t.Fatalf("CodeOf(err) = %q, want %q (err=%v)", errcode.CodeOf(err), errcode.DeadlineExceeded, err)
		}
	})

	t.Run("malformed json", func(t *testing.T) {
		t.Parallel()
		badBin := writeFakeGH(t, "printf '{not-json'\n")
		reader := NewGHPRReader(NewExecGHRunner(badBin, testGHEnv(t), 5*time.Second))
		_, err := reader.ListRootPRs(ctx, cwd)
		if !errors.Is(err, ErrGHMalformedOutput) || strings.Contains(err.Error(), "{not-json") {
			t.Fatalf("expected ErrGHMalformedOutput without raw stdout, got %v", err)
		}
	})

	t.Run("non github repo", func(t *testing.T) {
		t.Parallel()
		nonGHBin := writeFakeGH(t, "echo 'none of the git remotes configured for this repository point to a known GitHub host' >&2\nexit 1\n")
		reader := NewGHPRReader(NewExecGHRunner(nonGHBin, testGHEnv(t), 5*time.Second))
		_, err := reader.ListRootPRs(ctx, cwd)
		if !errors.Is(err, ErrGHNotGitHubRepo) {
			t.Fatalf("err = %v, want ErrGHNotGitHubRepo", err)
		}
	})
}

func TestTHE09GHReaderRefusesUnsafeArgsBeforeExec(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	cwd := t.TempDir()
	marker := filepath.Join(t.TempDir(), "invoked")
	bin := writeFakeGH(t, "touch '"+marker+"'\nprintf '[]'\n")
	reader := NewGHPRReader(NewExecGHRunner(bin, testGHEnv(t), 5*time.Second))

	unsafeBranches := []string{"", "-evil", "feat..main", "feat\n--exec", "feat branch", "feat~1", "feat.lock"}
	for _, b := range unsafeBranches {
		if _, err := reader.ListPRsByBranch(ctx, cwd, b); err == nil {
			t.Fatalf("ListPRsByBranch(%q) unexpectedly succeeded", b)
		}
	}
	if _, statErr := os.Stat(marker); !os.IsNotExist(statErr) {
		t.Fatalf("fake gh binary was executed despite unsafe arguments (statErr=%v)", statErr)
	}
}

type recordingEventSink struct {
	events []Change
}

func (s *recordingEventSink) OnWorkItemChange(ch *Change) {
	if ch != nil {
		s.events = append(s.events, *ch)
	}
}

func TestTHE09StoreLinkUnchangedBumpsLastAtNoEvent(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	f := newWorkitemsFixture(t)
	sink := &recordingEventSink{}
	f.store.SetEventSink(sink)

	item, _, err := f.store.GetOrCreateJiraItem(ctx, testWS1, testJiraSite, "PROJ-78")
	if err != nil {
		t.Fatalf("GetOrCreateJiraItem: %v", err)
	}
	in := &LinkInput{
		ItemID:     item.ItemID,
		TargetKind: TargetPR,
		TargetRef:  "acme/r#78",
		Source:     LinkSourcePR,
		State:      LinkStateLinked,
	}
	first, err := f.store.LinkItem(ctx, in)
	if err != nil {
		t.Fatalf("first LinkItem: %v", err)
	}
	eventsBefore := len(sink.events)
	changesBefore, err := f.store.ChangesSince(ctx, 0)
	if err != nil {
		t.Fatalf("ChangesSince: %v", err)
	}

	f.clk.Advance(30 * time.Second)
	second, err := f.store.LinkItem(ctx, in)
	if err != nil {
		t.Fatalf("second LinkItem: %v", err)
	}
	if !second.LastAt.Equal(first.LastAt.Add(30 * time.Second)) {
		t.Fatalf("LastAt = %v, want %v", second.LastAt, first.LastAt.Add(30*time.Second))
	}
	if len(sink.events) != eventsBefore {
		t.Fatalf("sink events grew from %d to %d on unchanged relink", eventsBefore, len(sink.events))
	}
	changesAfter, err := f.store.ChangesSince(ctx, 0)
	if err != nil {
		t.Fatalf("ChangesSince after: %v", err)
	}
	if len(changesAfter) != len(changesBefore) {
		t.Fatalf("journal rows grew from %d to %d on unchanged relink", len(changesBefore), len(changesAfter))
	}
}
