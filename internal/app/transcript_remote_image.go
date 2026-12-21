package app

// ReadRemoteImage (GPUI T.G5, FUG-549): the host fetches a remote https image that a message of the session
// shows, so the GPUI client needs no HTTP stack. The address is decided twice on the host and never by the
// client's claim: it must classify as a remote, allowed image (urlpolicy) and it must be annotated as one in
// a message of this session's stored transcript. Owner: application layer. Allowed callers: hostapi.

import (
	"context"
	"fmt"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/urlpolicy"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	// remoteImageSrcMax bounds the address a request may carry, like the annotator's own target cap.
	remoteImageSrcMax = 4096
	// remoteImageScanPage and remoteImageScanItems bound the search for the message that shows the address:
	// the newest 2000 items of the session, read 500 at a time, stopping at the first match.
	remoteImageScanPage  = 500
	remoteImageScanItems = 2000
)

// RemoteImageView is one fetched image; Data never reaches logs, errors or audit metadata.
type RemoteImageView struct {
	Data      []byte
	MediaType string
	Width     int32
	Height    int32
}

// ReadRemoteImageFor applies the Host API principal check, then reads the image.
func (t *Transcripts) ReadRemoteImageFor(ctx context.Context, principal, session, src string) (*RemoteImageView, error) {
	if err := t.checkRemoteImageRequest(ctx, principal, session, src); err != nil {
		return nil, err
	}
	if err := t.confirmImageShown(ctx, session, src); err != nil {
		return nil, err
	}
	img, err := t.images.Fetch(ctx, session, src)
	if err != nil {
		return nil, fmt.Errorf("read the remote image: %w", err)
	}
	// Both sides are capped far below int32 by workspace.ImageMaxSide.
	return &RemoteImageView{Data: img.Data, MediaType: img.MediaType, Width: int32(img.Width), Height: int32(img.Height)}, nil // #nosec G115 -- bounded by workspace.ImageMaxSide.
}

// checkRemoteImageRequest refuses what needs no read of the transcript: a caller that is not local, a request
// with no session or address, an unknown session, a locked vault, and an address that does not classify as a
// remote, allowed image.
func (t *Transcripts) checkRemoteImageRequest(ctx context.Context, principal, session, src string) error {
	if !IsLocalPrincipal(principal) {
		return errcode.New(errcode.PermissionDenied, "only local principals may read transcripts")
	}
	if session == "" || src == "" || len(src) > remoteImageSrcMax {
		return errcode.New(errcode.InvalidArgument, "a session and an image address are required")
	}
	if _, err := t.deps.Store.Snapshot(ctx, session); err != nil {
		return transcriptSessionError(err)
	}
	if !t.unlocked() {
		return errcode.New(errcode.VendorVaultLocked, "the vault is locked; the transcript cannot be read")
	}
	if class := urlpolicy.ClassifyImageSrc(src); src != strings.TrimSpace(src) || class.Kind != urlpolicy.KindRemote || !class.Allowed {
		return errcode.New(errcode.ImageRemoteNotInSession, "the address is not a remote image of this session")
	}
	return nil
}

// confirmImageShown answers from the verdict set when it can and scans the stored transcript when it cannot.
func (t *Transcripts) confirmImageShown(ctx context.Context, session, src string) error {
	known, denied := t.imageVerdicts.lookup(session, src)
	if known {
		return nil
	}
	if !denied {
		shown, err := t.sessionShowsImage(ctx, session, src)
		if err != nil {
			return err
		}
		if shown {
			t.imageVerdicts.recordShown(session, src)
			return nil
		}
		t.imageVerdicts.recordDenied(session, src)
	}
	return errcode.New(errcode.ImageRemoteNotInSession, "the address is not a remote image of this session")
}

// sessionShowsImage reads the newest messages of the session, newest first, and reports whether one of them
// annotates src as a remote, allowed image: the same reading the rows projection serves the client.
func (t *Transcripts) sessionShowsImage(ctx context.Context, session, src string) (bool, error) {
	var before int64
	for scanned := 0; scanned < remoteImageScanItems; scanned += remoteImageScanPage {
		items, err := t.deps.Store.Transcript(ctx, session, before, remoteImageScanPage)
		if err != nil {
			return false, transcriptSessionError(err)
		}
		if len(items) == 0 {
			return false, nil
		}
		for i := len(items) - 1; i >= 0; i-- {
			shown, showErr := t.itemShowsImage(ctx, session, &items[i], src)
			if showErr != nil || shown {
				return shown, showErr
			}
		}
		before = items[0].Sequence
	}
	return false, nil
}

func (t *Transcripts) itemShowsImage(ctx context.Context, session string, item *vendorstore.StoredItem, src string) (bool, error) {
	kind := transcript.Kind(item.Kind)
	if kind != transcript.UserMessage && kind != transcript.AssistantMessage {
		return false, nil
	}
	view, err := t.storedView(ctx, session, item)
	if err != nil {
		return false, err
	}
	// A user's message is plain text: the annotator reads no image in it, so none is served for it.
	annotations := transcript.AnnotateText(view.Text, kind == transcript.UserMessage)
	if annotations == nil {
		return false, nil
	}
	for _, image := range annotations.Images {
		if image.Src == src && image.Kind == string(urlpolicy.KindRemote) && image.Allowed {
			return true, nil
		}
	}
	return false, nil
}
