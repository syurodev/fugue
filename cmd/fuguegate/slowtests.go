package main

import (
	"bufio"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"slices"
	"strings"
	"time"
)

// slowtestsCommand is the subcommand name.
const slowtestsCommand = "slowtests"

// ErrSlowTests reports tests that ran longer than the per-test budget.
var ErrSlowTests = errors.New("tests above the time budget")

// slowTest is one finished test with its elapsed time and the budget it broke.
type slowTest struct {
	name    string
	elapsed time.Duration
	budget  time.Duration
}

// budgets holds the per-test budget: unit for every test, and e2e for the tests
// of the package whose path ends with e2ePkg (the real-host tests, which start
// processes and so get a larger one).
type budgets struct {
	unit   time.Duration
	e2ePkg string
	e2e    time.Duration
}

func (b budgets) of(pkg string) time.Duration {
	if b.e2ePkg != "" && strings.HasSuffix(pkg, "/"+strings.TrimPrefix(b.e2ePkg, "/")) {
		return b.e2e
	}
	return b.unit
}

// runSlowTests reads `go test -json` output from -json and prints every test
// whose elapsed time is above its budget (-max, or -e2e-max for -e2e-pkg), slowest first, so the cost of a suite is
// visible per test instead of only per package (quality-gates §6). Elapsed is
// taken from the run that wrote the log; the budget is therefore a report for
// the PR run under -race, never a speed assertion (those live in
// internal/perf).
func runSlowTests(args []string, stdout io.Writer) error {
	fs := newFlags(slowtestsCommand)
	in := fs.String("json", "", "go test -json output to read")
	budget := fs.Duration("max", 0, "budget: report every test that ran longer than this")
	e2ePkg := fs.String("e2e-pkg", "", "package path suffix of the real-host e2e tests, which get -e2e-max instead of -max")
	e2eBudget := fs.Duration("e2e-max", 0, "budget of the tests of -e2e-pkg")
	if err := fs.Parse(args); err != nil {
		return fmt.Errorf("%w: %w", ErrUsage, err)
	}
	if *in == "" || *budget <= 0 || (*e2ePkg != "") != (*e2eBudget > 0) {
		return fmt.Errorf("%w: slowtests needs -json and a positive -max; -e2e-pkg and -e2e-max go together", ErrUsage)
	}
	file, err := os.Open(*in)
	if err != nil {
		return fmt.Errorf("open %s: %w", *in, err)
	}
	slow, readErr := overBudget(file, budgets{unit: *budget, e2ePkg: *e2ePkg, e2e: *e2eBudget})
	if closeErr := file.Close(); readErr != nil || closeErr != nil {
		return fmt.Errorf("read %s: %w", *in, errors.Join(readErr, closeErr))
	}
	for _, s := range slow {
		if err := say(stdout, "SLOW %s: %s (budget %s)", s.name, s.elapsed, s.budget); err != nil {
			return err
		}
	}
	if len(slow) > 0 {
		return fmt.Errorf("%w: %d", ErrSlowTests, len(slow))
	}
	if *e2ePkg != "" {
		return say(stdout, "no test ran longer than %s (%s for %s)", *budget, *e2eBudget, *e2ePkg)
	}
	return say(stdout, "no test ran longer than %s", *budget)
}

// overBudget returns the tests whose pass or fail event reports more than their
// budget, slowest first. A test repeated by -count appears once per run.
func overBudget(r io.Reader, budget budgets) ([]slowTest, error) {
	var slow []slowTest
	err := eachEvent(r, func(ev testEvent) {
		if ev.Test == "" || ev.Elapsed == nil || (ev.Action != actionPass && ev.Action != actionFail) {
			return
		}
		if d, limit := time.Duration(*ev.Elapsed*float64(time.Second)), budget.of(ev.Package); d > limit {
			slow = append(slow, slowTest{name: ev.Package + "." + ev.Test, elapsed: d, budget: limit})
		}
	})
	if err != nil {
		return nil, err
	}
	slices.SortStableFunc(slow, func(a, b slowTest) int { return int(b.elapsed - a.elapsed) })
	return slow, nil
}

// testEvent is the part of a `go test -json` event the report reads.
type testEvent struct {
	Action  string
	Package string
	Test    string
	Elapsed *float64
}

// eachEvent calls fn for every `go test -json` event in r. Lines that are not
// JSON events (build output) are ignored.
func eachEvent(r io.Reader, fn func(testEvent)) error {
	sc := bufio.NewScanner(r)
	sc.Buffer(make([]byte, 0, 64<<10), 16<<20)
	for sc.Scan() {
		var ev testEvent
		if json.Unmarshal(sc.Bytes(), &ev) == nil {
			fn(ev)
		}
	}
	if err := sc.Err(); err != nil {
		return fmt.Errorf("scan test log: %w", err)
	}
	return nil
}
