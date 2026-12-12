package claude

// FUG-189: the rename_session control request. The wire shape was recorded
// from claude 2.1.346 (success carries no payload, the accepted name comes back
// as system/session_title_changed, an empty title is refused) and matches
// SDKControlRenameSessionRequest of the Claude Agent SDK.

import (
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

func TestRenameSessionSendsTheUserNameAndTheCLIEchoesItBack(t *testing.T) {
	t.Parallel()
	sess, cwd := startControlSession(t, fakeControlOKConfigDir)
	if err := sess.RenameSession(t.Context(), "  Fix the\nlogin   bug "); err != nil {
		t.Fatal(err)
	}
	requests := sentControlRequests(t, cwd, controlRenameSession)
	want := `"request":{"subtype":"rename_session","title":"Fix the login bug","source":"host"}`
	if len(requests) != 1 || !strings.Contains(requests[0], want) {
		t.Fatalf("rename requests = %q, want exactly one carrying %s", requests, want)
	}
	if title := waitTitle(t, sess); title != "Fix the login bug" {
		t.Fatalf("echoed title = %q, want the sanitised name", title)
	}
}

func TestRenameSessionRefusesAnEmptyTitleBeforeWriting(t *testing.T) {
	t.Parallel()
	sess, cwd := startControlSession(t, fakeControlOKConfigDir)
	for _, title := range []string{"", "   ", "\n\t\x00"} {
		err := sess.RenameSession(t.Context(), title)
		if got := errcode.CodeOf(err); got != errcode.InvalidArgument {
			t.Fatalf("title %q: error code = %q, want invalid_argument (err: %v)", title, got, err)
		}
	}
	if requests := sentControlRequests(t, cwd, controlRenameSession); len(requests) != 0 {
		t.Fatalf("an empty title reached the vendor: %q", requests)
	}
}

func TestRenameSessionRefusalFailsTypedWithoutLeaking(t *testing.T) {
	t.Parallel()
	sess, _ := startControlSession(t, fakeControlRefuseConfigDir)
	err := sess.RenameSession(t.Context(), "A name")
	if got := errcode.CodeOf(err); got != errcode.FailedPrecondition {
		t.Fatalf("error code = %q, want failed_precondition (err: %v)", got, err)
	}
	if strings.Contains(err.Error(), fakeControlVendorText) {
		t.Fatalf("the vendor's error text leaked: %v", err)
	}
}
