package classify

import (
	"encoding/json"
	"os"
	"path/filepath"
	"testing"

	"github.com/google/go-cmp/cmp"
)

// splitCasesFile is the table the desktop's splitter reads too (desktop/src/shared/sqlSplit),
// so the "statement at the cursor" the app highlights cannot drift from what the host runs.
const splitCasesFile = "split_cases.json"

type splitCase struct {
	Name       string   `json:"name"`
	Dialect    string   `json:"dialect"`
	SQL        string   `json:"sql"`
	Statements []string `json:"statements"`
}

func loadSplitCases(t *testing.T) []splitCase {
	t.Helper()
	raw, err := os.ReadFile(filepath.Join("testdata", splitCasesFile))
	if err != nil {
		t.Fatalf("read the shared split table: %v", err)
	}
	var table struct {
		Cases []splitCase `json:"cases"`
	}
	if err := json.Unmarshal(raw, &table); err != nil {
		t.Fatalf("parse the shared split table: %v", err)
	}
	if len(table.Cases) == 0 {
		t.Fatal("the shared split table has no case")
	}
	return table.Cases
}

func dialectOf(t *testing.T, name string) Dialect {
	t.Helper()
	switch name {
	case "postgres":
		return Postgres
	case "mysql":
		return MySQL
	}
	t.Fatalf("unknown dialect %q in the shared split table", name)
	return Postgres
}

func TestSharedSplitTable(t *testing.T) {
	t.Parallel()
	for _, c := range loadSplitCases(t) {
		t.Run(c.Dialect+"/"+c.Name, func(t *testing.T) {
			t.Parallel()
			statements := Split(c.SQL, dialectOf(t, c.Dialect))
			got := make([]string, 0, len(statements))
			for _, s := range statements {
				got = append(got, s.Text)
			}
			if diff := cmp.Diff(c.Statements, got); diff != "" {
				t.Errorf("statements of %q (-want +got):\n%s", c.SQL, diff)
			}
		})
	}
}
