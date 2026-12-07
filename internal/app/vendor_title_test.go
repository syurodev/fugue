package app

import (
	"testing"

	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// FUG-215 on the production wiring: a real adapter process (the test binary
// posing as the Claude CLI) answers generate_session_title, and the host
// stores the sanitised title and lists it on the session.
func TestVendorSessionTitleIsStoredAndListed(t *testing.T) {
	t.Parallel()
	f := newVendorServiceFixture(t)
	session := f.start(t, "title-start")
	if session.Title != "" {
		t.Fatalf("title of a new session = %q, want none", session.Title)
	}
	err := f.svc.Send(t.Context(), testAppPrincipal, VendorInput{CommandID: "title-send", SessionID: session.ID, Text: fakeTitleMarker + ": how do bloom filters work?"})
	if err != nil {
		t.Fatal(err)
	}
	testutil.Spin(t, "the generated title to reach the session list", func() bool {
		listed, _, listErr := f.svc.List(t.Context(), testAppPrincipal)
		return listErr == nil && len(listed) == 1 && listed[0].Title == fakeCLITitle
	})
}

// A resumed session hands the adapter the title the host already stores, so a
// name the user chose is never asked over.
func TestResumeSpecCarriesTheStoredTitle(t *testing.T) {
	t.Parallel()
	m := &VendorSessions{}
	info := &vendorstore.Session{Vendor: VendorClaude, ResumeHandle: "h", Title: "Named by the user"}
	spec := m.resumeSpecFor(info, &vendor.StartSpec{})
	if spec.Title != "Named by the user" || spec.ResumeSessionID != "h" {
		t.Fatalf("resume spec = %+v", spec)
	}
}
