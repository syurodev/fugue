package appwin

import (
	"os"
	"path/filepath"
	"testing"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/folderpicker"
	"github.com/syurodev/fugue/ui/internal/session"
)

func pngMagic() []byte {
	return []byte{0x89, 'P', 'N', 'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0}
}

func writeAttachPNG(t *testing.T) string {
	t.Helper()
	p := filepath.Join(t.TempDir(), "shot.png")
	if err := os.WriteFile(p, pngMagic(), 0o600); err != nil {
		t.Fatal(err)
	}
	return p
}

// pickAttachment runs the picker result through the worker and into the input.
func pickAttachment(t *testing.T, fx *composerFixture, tag, path string) {
	t.Helper()
	w := newFileViewWorker(func() fileViewClient { return nil })
	w.Start(t.Context())
	t.Cleanup(w.Stop)
	fx.sc.viewerWorker = w
	fx.sc.attachPicked(folderpicker.Result{Mode: folderpicker.ModeOpenAnyFile, Tag: tag, Path: path})
	awaitMention(t, fx, 1)
}

func TestAttachmentRoundTripFromPickerToTheHostCall(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{ImageInput: true})
	st := fx.state()
	pickAttachment(t, fx, attachTagPrefix+"s1", writeAttachPNG(t))
	if len(st.attach.items) != 1 || st.attach.items[0].mediaType != mediaPNG || st.attach.items[0].name != "shot.png" {
		t.Fatalf("attachments = %+v, want the picked png", st.attach.items)
	}

	st.area.SetText("what is wrong in this screenshot?")
	sess, _ := fx.sc.sidebar.Lookup("s1")
	fx.c.submit(fx.sc, st, sess, session.PostSend, true)
	calls := fx.awaitWrite()
	if len(calls) != 1 || calls[0].method != callSend || len(calls[0].attachments) != 1 {
		t.Fatalf("calls = %+v, want one send carrying the attachment", calls)
	}
	got := calls[0].attachments[0]
	if got.Name != "shot.png" || got.MediaType != mediaPNG || string(got.Data) != string(pngMagic()) {
		t.Fatalf("host received %+v", got)
	}
	if len(st.attach.items) != 0 {
		t.Fatal("sent attachments stayed in the composer")
	}
}

func TestUnsupportedAttachmentBlocksSendWithTheReason(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{ImageInput: false})
	st := fx.state()
	pickAttachment(t, fx, attachTagPrefix+"s1", writeAttachPNG(t))
	st.area.SetText("look")
	sess, _ := fx.sc.sidebar.Lookup("s1")
	if reason := fx.c.sessionHelper(sess, st); reason != "Claude does not accept images: remove shot.png to send." {
		t.Fatalf("helper = %q, want the refusal reason", reason)
	}
	fx.c.submit(fx.sc, st, sess, session.PostSend, true)
	if calls := fx.fake.taken(); len(calls) != 0 {
		t.Fatalf("a blocked attachment still posted %+v", calls)
	}
	if st.area.Text() != "look" || len(st.attach.items) != 1 {
		t.Fatal("a refused send must keep the text and the tile")
	}
	for _, a := range fx.c.roundActions(sess, true, true) {
		if !a.disabled {
			t.Fatalf("the arrow stayed enabled for a blocked attachment: %+v", a)
		}
	}

	// The draft refuses the same way and keeps what the user typed.
	seedDraftWorkspaces(fx.sc, false)
	fx.sc.openDraft(testWorkspace)
	d := fx.c.draft
	pickAttachment(t, fx, attachDraftTag, writeAttachPNG(t))
	d.area.SetText("look")
	fx.c.submitDraft(fx.sc)
	if d.starting || d.lastErr == "" {
		t.Fatalf("draft starting=%v lastErr=%q, want a refusal that starts nothing", d.starting, d.lastErr)
	}
}

func TestDraftFirstSendCarriesAttachmentsToTheFollowUpSend(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{ImageInput: true})
	seedDraftWorkspaces(fx.sc, false)
	fx.sc.openDraft(testWorkspace)
	d := fx.c.draft
	pickAttachment(t, fx, attachDraftTag, writeAttachPNG(t))
	d.area.SetText("explain")
	fx.c.submitDraft(fx.sc)
	if calls := fx.awaitWrite(); len(calls) != 1 || calls[0].method != callStart {
		t.Fatalf("calls = %+v, want the start first", calls)
	}
	fx.sc.applyPostResult(session.PostResult{
		Kind: session.PostStart, Started: startedID,
		StartedSession: client.Session{ID: startedID, Vendor: client.VendorClaude, State: stateReady, WorkspaceID: testWorkspace},
	})
	calls := fx.awaitWrite()
	if len(calls) != 2 || calls[1].method != callSend || len(calls[1].attachments) != 1 {
		t.Fatalf("calls = %+v, want the follow-up send to carry the attachment", calls)
	}
}

func TestAttachmentErrorsAreWordedWithoutThePath(t *testing.T) {
	t.Parallel()
	for err, want := range map[error]string{
		client.ErrAttachmentTooLarge: "That file is over the 20 MB attachment limit.",
		client.ErrAttachmentType:     "Only images, PDFs and text files can be attached.",
		client.ErrAttachmentNotFile:  "Choose a file, not a folder.",
	} {
		if got := attachErrorMessage(err); got != want {
			t.Errorf("attachErrorMessage(%v) = %q, want %q", err, got, want)
		}
	}
	if got := attachErrorMessage(os.ErrPermission); got != "The file could not be read." {
		t.Errorf("an unknown failure = %q", got)
	}
}
