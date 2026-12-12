package agy

// The quota reading over the fake agy binary (this test binary re-execed) and
// over parseUsage directly: the documented document, the signed-out, timeout,
// exit-2 and malformed outputs that all mean "quota unknown" or "no quota for
// this login", and a hostile document (FUG-128).

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendor"
)

func mustTime(t *testing.T, value string) time.Time {
	t.Helper()
	parsed, err := time.Parse(time.RFC3339, value)
	if err != nil {
		t.Fatal(err)
	}
	return parsed
}

func readQuotaOf(t *testing.T, configDir string, opts ...Option) (vendor.QuotaReading, error) {
	t.Helper()
	a := listingTestAdapter(t, append([]Option{WithProbeTimeout(10 * time.Second)}, opts...)...)
	return a.ReadQuota(t.Context(), vendor.AccountHome{ConfigDir: configDir})
}

func TestReadQuotaParsesTheTwoGroupsWithAWeeklyAndAFiveHourBucket(t *testing.T) {
	t.Parallel()
	reading, err := readQuotaOf(t, "")
	limit := reading.Limit
	if err != nil || !reading.Known || !limit.Complete {
		t.Fatalf("reading = %+v, err = %v, want a known, complete reading", reading, err)
	}
	weekly := mustTime(t, usageWeeklyReset)
	fiveHour := mustTime(t, usageFiveHourReset)
	want := []vendor.Window{
		{Name: windowG1B1, Group: "Gemini Models", Label: "7d", Utilization: 0.38, ResetsAt: weekly, Status: statusOK},
		{Name: windowG1B2, Group: "Gemini Models", Label: "5h", Utilization: 0.85, ResetsAt: fiveHour, Status: statusOK},
		{Name: "g2_b1", Group: "Claude and GPT models", Label: "7d", Utilization: 0.1, ResetsAt: weekly, Status: statusOK},
		{Name: "g2_b2", Group: "Claude and GPT models", Label: "5h", Utilization: 1, ResetsAt: fiveHour, Status: "rejected"},
	}
	if len(limit.Windows) != len(want) {
		t.Fatalf("windows = %+v, want %d", limit.Windows, len(want))
	}
	for i := range want {
		if limit.Windows[i] != want[i] {
			t.Errorf("window %d = %+v, want %+v (the buckets decide, never the response text)", i, limit.Windows[i], want[i])
		}
	}
}

func TestReadQuotaOutputThatIsNotAQuotaIsUnknownNeverAFailure(t *testing.T) {
	t.Parallel()
	for name, configDir := range map[string]string{
		"signed out, prints the sign-in link": fakeUsageSignedOutConfigDir,
		"malformed JSON":                      fakeUsageMalformedConfigDir,
		"output past the cap":                 fakeUsageFloodConfigDir,
		"a document without a usable bucket":  fakeUsageNoBucketsConfigDir,
		"another failing exit":                fakeUsageFailsConfigDir,
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			reading, err := readQuotaOf(t, configDir)
			if err != nil || reading.Known {
				t.Fatalf("reading = %+v, err = %v, want an unknown quota and no error", reading, err)
			}
		})
	}
}

func TestReadQuotaForAnAPIKeyLoginIsNoQuotaForThatLogin(t *testing.T) {
	t.Parallel()
	reading, err := readQuotaOf(t, fakeUsageNoQuotaLoginConfigDir)
	if err != nil || !reading.Known || !reading.Limit.Complete || len(reading.Limit.Windows) != 0 {
		t.Fatalf("reading = %+v, err = %v, want a known, complete reading with no windows", reading, err)
	}
}

func TestReadQuotaATimeoutIsTypedAndStopsTheCommand(t *testing.T) {
	t.Parallel()
	// A signed-out agy waits 60 s after printing its sign-in link; the check
	// limit ends it. goleak and the tree test below show nothing survives.
	reading, err := readQuotaOf(t, fakeUsageWaitsConfigDir, WithProbeTimeout(400*time.Millisecond))
	if errcode.CodeOf(err) != errcode.DeadlineExceeded || reading.Known {
		t.Fatalf("reading = %+v, err = %v, want the typed timeout", reading, err)
	}
}

func TestReadQuotaStopsTheWholeProcessTreeWhenTheLimitEnds(t *testing.T) {
	t.Parallel()
	pidFile := filepath.Join(t.TempDir(), "child.pid")
	_, err := readQuotaOf(t, fakeUsageChildPrefix+pidFile, WithProbeTimeout(1500*time.Millisecond))
	if errcode.CodeOf(err) != errcode.DeadlineExceeded {
		t.Fatalf("error = %v, want the typed timeout", err)
	}
	raw, rErr := os.ReadFile(filepath.Clean(pidFile))
	if rErr != nil {
		t.Fatalf("the fake did not record its child: %v", rErr)
	}
	pid, aErr := strconv.Atoi(strings.TrimSpace(string(raw)))
	if aErr != nil {
		t.Fatal(aErr)
	}
	testutil.Poll(t, "the helper process of the stopped command to be gone", func() bool { return processGone(pid) })
}

func TestReadQuotaRunsOnlyTheDocumentedCommandInTheNeutralDirectory(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	record := filepath.Join(t.TempDir(), "usage-spawn.json")
	// The fake refuses a leaked secret, a terminal and any other argument.
	a := listingTestAdapter(t, WithListingDir(dir))
	a.HostEnv = []string{"HOME=/home/REDACTED", "FUGUE_VAULT_KEY=secret", "FUGUE_TEST_OUTER_SECRET=secret"}
	reading, err := a.ReadQuota(t.Context(), vendor.AccountHome{ConfigDir: fakeUsageRecordPrefix + record})
	if err != nil || len(reading.Limit.Windows) != 4 {
		t.Fatalf("reading = %+v, err = %v: the fake refuses a leaked secret, a terminal or other arguments", reading, err)
	}
	raw, err := os.ReadFile(filepath.Clean(record))
	if err != nil {
		t.Fatalf("the fake did not record its spawn: %v", err)
	}
	var spawn struct {
		Argv []string `json:"argv"`
		Cwd  string   `json:"cwd"`
	}
	if json.Unmarshal(raw, &spawn) != nil {
		t.Fatalf("recorded spawn %q is not the documented shape", raw)
	}
	wantDir, err := filepath.EvalSymlinks(dir)
	if err != nil {
		t.Fatal(err)
	}
	if got := strings.Join(spawn.Argv[1:], " "); got != "-p /usage --output-format json" || spawn.Cwd != wantDir {
		t.Fatalf("spawn = %+v, want `-p /usage --output-format json` in the neutral directory %q", spawn, wantDir)
	}
}

func TestReadQuotaTreatsAHostileDocumentAsUntrusted(t *testing.T) {
	t.Parallel()
	reading, err := readQuotaOf(t, fakeUsageHostileConfigDir)
	limit := reading.Limit
	if err != nil || !reading.Known {
		t.Fatalf("reading = %+v, err = %v, want a reading from the bounded part of the document", reading, err)
	}
	if want := maxUsageGroups * maxUsageBuckets; len(limit.Windows) != want {
		t.Fatalf("windows = %d, want the caps (%d groups of %d buckets)", len(limit.Windows), maxUsageGroups, maxUsageBuckets)
	}
	first := limit.Windows[0]
	if len([]rune(first.Group)) > vendor.MaxQuotaGroupRunes || strings.ContainsAny(first.Group, "\x1b\u202e\u200b") || !strings.HasPrefix(first.Group, "Evil[2J x") {
		t.Fatalf("group = %q, want plain text capped at %d runes", first.Group, vendor.MaxQuotaGroupRunes)
	}
	for _, w := range limit.Windows {
		if w.Utilization < 0 || w.Utilization > 1 {
			t.Errorf("window %s utilization = %v, want it clamped into [0, 1]", w.Name, w.Utilization)
		}
	}
}

func TestReadQuotaWithoutABinaryOrADirectoryIsTyped(t *testing.T) {
	t.Parallel()
	missing := NewAdapter(nil, WithBinary(filepath.Join(t.TempDir(), "missing-agy")), WithListingDir(t.TempDir()))
	if _, err := missing.ReadQuota(t.Context(), vendor.AccountHome{}); errcode.CodeOf(err) != errcode.NotFound {
		t.Fatalf("missing binary: error = %v, want not found", err)
	}
	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	noDir := NewAdapter(nil, WithBinary(exe))
	if _, err := noDir.ReadQuota(t.Context(), vendor.AccountHome{}); errcode.CodeOf(err) != errcode.FailedPrecondition {
		t.Fatalf("no listing directory: error = %v, want a failed precondition", err)
	}
}

func TestParseUsageReadsTheBucketsWhicheverFieldsNameThem(t *testing.T) {
	t.Parallel()
	for name, tc := range map[string]struct {
		doc  string
		want []vendor.Window
	}{
		"refresh window label": {
			`{"command":{"data":{"groups":[{"display_name":"Gemini","buckets":[
				{"display_name":"Gemini limit","refresh_window_label":"Weekly","remaining_fraction":0.5},
				{"refresh_window_label":"5 hours","remaining_fraction":0.25}]}]}}}`,
			[]vendor.Window{
				{Name: windowG1B1, Group: "Gemini", Label: "7d", Utilization: 0.5, Status: statusOK},
				{Name: windowG1B2, Group: "Gemini", Label: "5h", Utilization: 0.75, Status: statusOK},
			},
		},
		"unrecognised window keeps the vendor text": {
			`{"command":{"data":{"groups":[{"name":"G","buckets":[{"window":"Monthly","remaining_fraction":1}]}]}}}`,
			[]vendor.Window{{Name: windowG1B1, Group: "G", Label: "Monthly", Utilization: 0, Status: statusOK}},
		},
		"a bucket with no text has an empty label and a group with no name a numbered one": {
			`{"command":{"data":{"groups":[{"buckets":[{"remaining_fraction":0.5}]}]}}}`,
			[]vendor.Window{{Name: windowG1B1, Group: "Group 1", Utilization: 0.5, Status: statusOK}},
		},
		"a bucket without a fraction or a disabled one is skipped": {
			`{"command":{"data":{"groups":[{"name":"G","buckets":[
				{"window":"weekly"},{"window":"weekly","remaining_fraction":0.5,"disabled":true},
				{"window":"5h","remaining_fraction":0.4,"reset_time":"not a time"}]}]}}}`,
			[]vendor.Window{{Name: "g1_b3", Group: "G", Label: "5h", Utilization: 0.6, Status: statusOK}},
		},
		"fields of the wrong type cost only the field": {
			`{"command":{"data":{"groups":[{"name":7,"buckets":[{"window":["weekly"],"remaining_fraction":0.5,"reset_time":12}]}]}}}`,
			[]vendor.Window{{Name: windowG1B1, Group: "Group 1", Utilization: 0.5, Status: statusOK}},
		},
		"a boundary fraction is exact at the gate": {
			`{"command":{"data":{"groups":[{"name":"G","buckets":[{"window":"5h","remaining_fraction":0.15}]}]}}}`,
			[]vendor.Window{{Name: windowG1B1, Group: "G", Label: "5h", Utilization: vendor.QuotaGateThreshold, Status: statusOK}},
		},
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			reading := parseUsage(tc.doc)
			if !reading.Known || len(reading.Limit.Windows) != len(tc.want) {
				t.Fatalf("reading = %+v, want %d windows", reading, len(tc.want))
			}
			for i := range tc.want {
				if reading.Limit.Windows[i] != tc.want[i] {
					t.Errorf("window %d = %+v, want %+v", i, reading.Limit.Windows[i], tc.want[i])
				}
			}
		})
	}
}

func TestParseUsageSaysUnknownForAnythingThatIsNotTheDocument(t *testing.T) {
	t.Parallel()
	for name, doc := range map[string]string{
		"empty":                     "",
		"text":                      "Please sign in: https://example.invalid/",
		"an array":                  `[]`,
		"no command":                `{"response":"hi"}`,
		"no groups":                 `{"command":{"data":{"groups":[]}}}`,
		"groups of the wrong type":  `{"command":{"data":{"groups":"x"}}}`,
		"buckets of the wrong type": `{"command":{"data":{"groups":[{"name":"G","buckets":"x"}]}}}`,
		"only the response text":    `{"response":"Gemini Models: 50% remaining (weekly)"}`,
	} {
		if got := parseUsage(doc); got.Known {
			t.Errorf("%s: parseUsage = %+v, want an unknown quota", name, got)
		}
	}
}
