package main

import (
	"errors"
	"os"
	"path/filepath"
	"testing"

	"github.com/google/go-cmp/cmp"
)

const jsonFlag = "-json"

// Every test above the budget is reported slowest first, with subtests and
// repeated runs named; a package result and a fast test are not.
func TestSlowtestsReportsEveryTestAboveTheBudget(t *testing.T) {
	t.Parallel()
	log := `{"Action":"pass","Package":"p","Test":"TestFast","Elapsed":0.2}
{"Action":"pass","Package":"p","Test":"TestSlow","Elapsed":12.5}
{"Action":"fail","Package":"q","Test":"TestSlowest/sub","Elapsed":90}
{"Action":"run","Package":"p","Test":"TestSlow"}
{"Action":"pass","Package":"p","Elapsed":400}
not json
`
	path := filepath.Join(t.TempDir(), "t.json")
	if err := os.WriteFile(path, []byte(log), 0o600); err != nil {
		t.Fatal(err)
	}
	out, err := execute(t, slowtestsCommand, jsonFlag, path, "-max", "10s")
	if !errors.Is(err, ErrSlowTests) {
		t.Fatalf("err = %v, want ErrSlowTests", err)
	}
	want := "SLOW q.TestSlowest/sub: 1m30s (budget 10s)\nSLOW p.TestSlow: 12.5s (budget 10s)\n"
	if diff := cmp.Diff(want, out); diff != "" {
		t.Errorf("report (-want +got):\n%s", diff)
	}
	if within, withinErr := execute(t, slowtestsCommand, jsonFlag, path, "-max", "5m"); withinErr != nil || within != "no test ran longer than 5m0s\n" {
		t.Errorf("within budget: out %q, err %v", within, withinErr)
	}
	e2e := `{"Action":"pass","Package":"x/cmd/fugue","Test":"TestE2E","Elapsed":14}
{"Action":"pass","Package":"x/cmd/fugue","Test":"TestE2ESlow","Elapsed":16}
{"Action":"pass","Package":"x/internal/app","Test":"TestUnit","Elapsed":2}
`
	e2ePath := filepath.Join(t.TempDir(), "e2e.json")
	if err = os.WriteFile(e2ePath, []byte(e2e), 0o600); err != nil {
		t.Fatal(err)
	}
	out, err = execute(t, slowtestsCommand, jsonFlag, e2ePath, "-max", "1s", "-e2e-pkg", "cmd/fugue", "-e2e-max", "15s")
	if !errors.Is(err, ErrSlowTests) {
		t.Fatalf("e2e budget: err = %v, want ErrSlowTests", err)
	}
	wantE2E := "SLOW x/cmd/fugue.TestE2ESlow: 16s (budget 15s)\nSLOW x/internal/app.TestUnit: 2s (budget 1s)\n"
	if diff := cmp.Diff(wantE2E, out); diff != "" {
		t.Errorf("e2e report (-want +got):\n%s", diff)
	}
	for _, args := range [][]string{{slowtestsCommand, jsonFlag, path, "-max", "1s", "-e2e-pkg", "cmd/fugue"}, {slowtestsCommand}, {slowtestsCommand, jsonFlag, path}, {slowtestsCommand, jsonFlag, path, "-max", "0s"}} {
		if _, err := execute(t, args...); !errors.Is(err, ErrUsage) {
			t.Errorf("%v: err = %v, want ErrUsage", args, err)
		}
	}
	if _, missingErr := execute(t, slowtestsCommand, jsonFlag, filepath.Join(t.TempDir(), "missing.json"), "-max", "1s"); missingErr == nil {
		t.Error("a missing log must fail")
	}
}

func TestSlowtestsReportsBothBudgetsWhenWithinLimit(t *testing.T) {
	t.Parallel()
	e2eOK := `{"Action":"pass","Package":"x/cmd/fugue","Test":"TestE2E","Elapsed":14}
`
	e2eOKPath := filepath.Join(t.TempDir(), "e2e-ok.json")
	if err := os.WriteFile(e2eOKPath, []byte(e2eOK), 0o600); err != nil {
		t.Fatal(err)
	}
	if okOut, okErr := execute(t, slowtestsCommand, jsonFlag, e2eOKPath, "-max", "1s", "-e2e-pkg", "cmd/fugue", "-e2e-max", "15s"); okErr != nil || okOut != "no test ran longer than 1s (15s for cmd/fugue)\n" {
		t.Errorf("two-budget within limit: out %q, err %v", okOut, okErr)
	}
}
