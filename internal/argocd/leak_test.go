package argocd

import (
	"database/sql"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// TestArgoE14NothingSecretInLogsErrorsStateOrStore drives every path that touches a
// password or token and then looks for them in the log, in the errors, in what
// the service returns and in every column of the SQL store.
func TestArgoE14NothingSecretInLogsErrorsStateOrStore(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := f.local("leak")
	saved := f.save(&p, testPassword)
	st := f.connect(saved.ID)
	token, _ := f.svc.liveToken(f.svc.sessionFor(saved.ID))
	f.argo.revokeAll()
	f.argo.setPassword("rotated-" + testPassword)
	var errs []error
	for range 3 {
		_, err := f.svc.Request(t.Context(), saved.ID, "", EndpointApplications)
		errs = append(errs, err)
		f.clk.Advance(backoff(3))
	}
	_, err := f.svc.Connect(t.Context(), saved.ID, "")
	errs = append(errs, err)
	bad := f.local("badtok")
	bad.AuthMode, bad.Username = AuthAPIToken, ""
	sb := f.save(&bad, "api-token-value-123456")
	_, err = f.svc.Connect(t.Context(), sb.ID, "")
	errs = append(errs, err)
	got, listErr := f.svc.List(t.Context(), "")
	if listErr != nil {
		t.Fatal(listErr)
	}
	secrets := []string{testPassword, "rotated-" + testPassword, "api-token-value-123456", token.Reveal()}
	surfaces := map[string]string{"log": f.logs.String(), "listing": fmtAll(got), "status": fmtAll(st)}
	for i, e := range errs {
		if e != nil {
			surfaces["error "+string(rune('0'+i))] = e.Error()
		}
	}
	for name, blob := range surfaces {
		for _, s := range secrets {
			if strings.Contains(blob, s) {
				t.Errorf("%s contains a secret value", name)
			}
		}
		for _, h := range []string{"Authorization", "Set-Cookie", "Cookie:"} {
			if name == "log" && strings.Contains(blob, h+"=") {
				t.Errorf("log carries the header %s", h)
			}
		}
	}
	if !strings.Contains(f.logs.String(), "argocd request") {
		t.Fatal("the debug log line did not run, so the check above proves nothing")
	}
	assertStoreHolds(t, f.db, secrets)
	if errcode.CodeOf(errs[len(errs)-1]) != errcode.ArgoCDAuthFailed {
		t.Fatalf("last error code = %q", errcode.CodeOf(errs[len(errs)-1]))
	}
}

// assertStoreHolds checks that no table of the database holds a secret in the
// clear. The sealed profile and the secret store are encrypted; the check also
// covers the plain columns.
func assertStoreHolds(t *testing.T, db *sql.DB, secrets []string) {
	t.Helper()
	for _, table := range []string{"argocd_profiles", "secret_records"} {
		rows, err := db.QueryContext(t.Context(), "SELECT * FROM "+table)
		if err != nil {
			t.Fatal(err)
		}
		cols, _ := rows.Columns()
		for rows.Next() {
			vals := make([]any, len(cols))
			ptrs := make([]any, len(cols))
			for i := range vals {
				ptrs[i] = &vals[i]
			}
			if err := rows.Scan(ptrs...); err != nil {
				t.Fatal(err)
			}
			for i, v := range vals {
				text := fmtAll(v)
				for _, s := range secrets {
					if s != "" && strings.Contains(text, s) {
						t.Errorf("table %s column %s holds a secret in the clear", table, cols[i])
					}
				}
			}
		}
		if err := rows.Close(); err != nil {
			t.Fatal(err)
		}
	}
}

func fmtAll(v any) string { return strings.TrimSpace(sprint(v)) }
