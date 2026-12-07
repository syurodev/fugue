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

	// The title is sealed (INV-09): a locked vault lists no title, so clients
	// fall back to vendor and root, and the unlock brings it back.
	f.hp.Vault().Lock()
	listed, _, err := f.svc.List(t.Context(), testAppPrincipal)
	if err != nil || len(listed) != 1 || listed[0].Title != "" {
		t.Fatalf("list with a locked vault = %+v, %v, want no title", listed, err)
	}
	unlockCheapVault(t, f.hp)
	listed, _, err = f.svc.List(t.Context(), testAppPrincipal)
	if err != nil || len(listed) != 1 || listed[0].Title != fakeCLITitle {
		t.Fatalf("list after unlock = %+v, %v, want the title back", listed, err)
	}
}

// A resumed session tells the adapter the host already stores a title, so a
// name the user chose is never asked over; the title itself stays sealed.
func TestResumeSpecCarriesTheStoredTitle(t *testing.T) {
	t.Parallel()
	m := &VendorSessions{}
	info := &vendorstore.Session{Vendor: VendorClaude, ResumeHandle: "h", TitlePayloadID: "p1"}
	spec := m.resumeSpecFor(info, &vendor.StartSpec{})
	if !spec.HasTitle || spec.ResumeSessionID != "h" {
		t.Fatalf("resume spec = %+v", spec)
	}
}
