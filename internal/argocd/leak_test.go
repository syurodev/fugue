package argocd

import (
	"database/sql"
	"fmt"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

const (
	testAPIKeyValue = "api-token-value-123456"
	queryProfiles   = "SELECT * FROM argocd_profiles"
	queryRecords    = "SELECT * FROM secret_records"
)

// TestArgoE14NothingSecretInLogsErrorsStateOrStore drives every path that touches
// a password or token and then looks for them in the log, in the errors, in what
// the service returns and in every column of the SQL store.
func TestArgoE14NothingSecretInLogsErrorsStateOrStore(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := f.local("leak")
	saved := f.save(&p, testPassword)
	st := f.connect(saved.ID)
	token, _ := f.svc.liveToken(f.svc.sessionFor(saved.ID))
	errs := f.failEveryWay(saved.ID)
	got, err := f.svc.List(t.Context(), "")
	if err != nil {
		t.Fatal(err)
	}
	secrets := []string{testPassword, "rotated-" + testPassword, testAPIKeyValue, token.Reveal()}
	surfaces := map[string]string{"log": f.logs.String(), "listing": fmt.Sprintf("%+v", got), "status": fmt.Sprintf("%+v", st)}
	for i, e := range errs {
		surfaces[fmt.Sprintf("error %d", i)] = e.Error()
	}
	for name, blob := range surfaces {
		for _, s := range secrets {
			if strings.Contains(blob, s) {
				t.Errorf("%s contains a secret value", name)
			}
		}
	}
	for _, h := range []string{"Authorization=", "Set-Cookie=", "Cookie="} {
		if strings.Contains(f.logs.String(), h) {
			t.Errorf("the log carries the header %s", h)
		}
	}
	if !strings.Contains(f.logs.String(), "argocd request") {
		t.Fatal("the debug log line did not run, so the checks above prove nothing")
	}
	assertStoreHolds(t, f.db, secrets)
	if last := errs[len(errs)-1]; errcode.CodeOf(last) != errcode.ArgoCDAuthFailed {
		t.Fatalf("last error code = %q", errcode.CodeOf(last))
	}
}

// failEveryWay makes a profile fail to log in, a token fail to connect and
// returns the errors; every one of them must be free of secrets.
func (f *fixture) failEveryWay(id string) []error {
	f.argo.revokeAll()
	f.argo.setPassword("rotated-" + testPassword)
	errs := make([]error, 0, 5)
	for range 3 {
		_, err := f.svc.Request(f.t.Context(), id, "", EndpointApplications)
		errs = append(errs, err)
		f.clk.Advance(backoff(maxLoginFailures))
	}
	bad := f.local("badtok")
	bad.AuthMode, bad.Username = AuthAPIToken, ""
	sb := f.save(&bad, testAPIKeyValue)
	_, err := f.svc.Connect(f.t.Context(), sb.ID, "")
	errs = append(errs, err)
	_, err = f.svc.Connect(f.t.Context(), id, "")
	return append(errs, err)
}

// assertStoreHolds checks that no table of the database holds a secret in the
// clear. The sealed profile and the secret store are encrypted; the check also
// covers the plain columns.
func assertStoreHolds(t *testing.T, db *sql.DB, secrets []string) {
	t.Helper()
	for table, query := range map[string]string{
		"argocd_profiles": queryProfiles,
		"records":         queryRecords,
	} {
		for _, cell := range dumpRows(t, db, query) {
			for _, s := range secrets {
				if strings.Contains(cell, s) {
					t.Errorf("table %s holds a secret in the clear", table)
				}
			}
		}
	}
}

// dumpRows returns every cell of a query as text.
func dumpRows(t *testing.T, db *sql.DB, query string) []string {
	t.Helper()
	rows, err := db.QueryContext(t.Context(), query)
	if err != nil {
		t.Fatal(err)
	}
	defer func() {
		if closeErr := rows.Close(); closeErr != nil {
			t.Error(closeErr)
		}
	}()
	cols, err := rows.Columns()
	if err != nil {
		t.Fatal(err)
	}
	var cells []string
	for rows.Next() {
		vals := make([]any, len(cols))
		ptrs := make([]any, len(cols))
		for i := range vals {
			ptrs[i] = &vals[i]
		}
		if err := rows.Scan(ptrs...); err != nil {
			t.Fatal(err)
		}
		for _, v := range vals {
			if b, ok := v.([]byte); ok {
				v = string(b)
			}
			cells = append(cells, fmt.Sprint(v))
		}
	}
	if err := rows.Err(); err != nil {
		t.Fatal(err)
	}
	return cells
}
