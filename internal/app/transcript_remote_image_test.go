package app

import (
	"bytes"
	"context"
	"crypto/x509"
	"encoding/json"
	"image"
	"image/png"
	"net/http"
	"net/http/httptest"
	"net/netip"
	"net/url"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/remoteimage"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendorstore"
)

type loopbackResolver struct{}

func (loopbackResolver) LookupNetIP(context.Context, string, string) ([]netip.Addr, error) {
	return []netip.Addr{netip.MustParseAddr("127.0.0.1")}, nil
}

// imageRig serves a PNG over TLS on loopback and fetches it as https://example.com:PORT, so the host's
// annotation (a public https address) and the fetcher's test hooks meet.
func imageRig(t *testing.T) (f *transcriptFixture, src string) {
	t.Helper()
	var buf bytes.Buffer
	if err := png.Encode(&buf, image.NewGray(image.Rect(0, 0, 4, 3))); err != nil {
		t.Fatal(err)
	}
	server := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		if _, err := w.Write(buf.Bytes()); err != nil {
			return
		}
	}))
	t.Cleanup(server.Close)
	pool := x509.NewCertPool()
	pool.AddCert(server.Certificate())
	f = newTranscriptFixture(t, nil)
	f.service.images = remoteimage.New(&remoteimage.Options{
		Clock: f.clock, Resolver: loopbackResolver{}, RootCAs: pool, AllowAddr: netip.Addr.IsLoopback,
	})
	u, err := url.Parse(server.URL)
	if err != nil {
		t.Fatal(err)
	}
	return f, "https://example.com:" + u.Port() + "/pic.png"
}

func recordMessage(t *testing.T, f *transcriptFixture, kind transcript.Kind, id, text string) {
	t.Helper()
	item := transcript.Item{ID: id, SessionID: testSession, TurnID: testTurn, Kind: kind}
	if kind == transcript.UserMessage {
		item.Metadata, item.Content = transcript.UserMessageMetadata{Origin: rowsUser}, transcript.UserMessageContent{Text: text}
	} else {
		item.Metadata, item.Content = transcript.AssistantMessageMetadata{ModelID: transcriptTestModel}, transcript.AssistantMessageContent{Text: text}
	}
	if err := f.service.RecordItem(t.Context(), testSession, 2, &item, nil); err != nil {
		t.Fatal(err)
	}
}

func TestReadRemoteImageServesAnImageTheSessionShows(t *testing.T) {
	t.Parallel()
	f, src := imageRig(t)
	recordMessage(t, f, transcript.AssistantMessage, "m1", "Look ![pic]("+src+") here")
	img, err := f.service.ReadRemoteImageFor(t.Context(), string(KindApp), testSession, src)
	if err != nil {
		t.Fatal(err)
	}
	if img.MediaType != cmpPNG || img.Width != 4 || img.Height != 3 || len(img.Data) == 0 {
		t.Fatalf("image = %s %dx%d", img.MediaType, img.Width, img.Height)
	}
}

func TestReadRemoteImageRefusesWhatTheSessionDoesNotShow(t *testing.T) {
	t.Parallel()
	f, src := imageRig(t)
	recordMessage(t, f, transcript.AssistantMessage, "m1", "No picture here, only a link: ["+src+"]("+src+") and `![x]("+src+")` in code\n"+
		"![local](./a.png) ![http](http://example.com/a.png) ![x](https://127.0.0.1/a.png)")
	other := strings.Replace(src, "pic.png", "other.png", 1)
	cases := map[string]string{
		"a link, not an image":         src,
		"an address never shown":       other,
		"a local path":                 "./a.png",
		"http":                         "http://example.com/a.png",
		"a private literal":            "https://127.0.0.1/a.png",
		"padded with a space":          " " + other,
		"a data url":                   "data:image/png;base64,AAAA",
		"a file url":                   "file:///etc/passwd",
		"a public address never shown": "https://example.com/never.png",
	}
	for name, raw := range cases {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			_, err := f.service.ReadRemoteImageFor(t.Context(), string(KindApp), testSession, raw)
			if got := errcode.CodeOf(err); got != errcode.ImageRemoteNotInSession {
				t.Fatalf("code = %q (%v), want %q", got, err, errcode.ImageRemoteNotInSession)
			}
		})
	}
}

func TestReadRemoteImageChecksThePrincipalSessionAndVault(t *testing.T) {
	t.Parallel()
	f, src := imageRig(t)
	recordMessage(t, f, transcript.AssistantMessage, "m1", "![pic]("+src+")")
	if _, err := f.service.ReadRemoteImageFor(t.Context(), "agent:x", testSession, src); errcode.CodeOf(err) != errcode.PermissionDenied {
		t.Fatalf("a non-local principal: %v", err)
	}
	if _, err := f.service.ReadRemoteImageFor(t.Context(), string(KindApp), "", src); errcode.CodeOf(err) != errcode.InvalidArgument {
		t.Fatalf("an empty session: %v", err)
	}
	if _, err := f.service.ReadRemoteImageFor(t.Context(), string(KindApp), testSession, ""); errcode.CodeOf(err) != errcode.InvalidArgument {
		t.Fatalf("an empty address: %v", err)
	}
	if _, err := f.service.ReadRemoteImageFor(t.Context(), string(KindApp), "nope", src); errcode.CodeOf(err) != errcode.TranscriptSessionNotFound {
		t.Fatalf("an unknown session: %v", err)
	}
	f.vault.Lock()
	if _, err := f.service.ReadRemoteImageFor(t.Context(), string(KindApp), testSession, src); errcode.CodeOf(err) != errcode.VendorVaultLocked {
		t.Fatalf("a locked vault: %v", err)
	}
}

func TestReadRemoteImageServesNothingForAUserMessage(t *testing.T) {
	t.Parallel()
	f, src := imageRig(t)
	recordMessage(t, f, transcript.UserMessage, "u1", "![mine]("+src+")")
	_, err := f.service.ReadRemoteImageFor(t.Context(), string(KindApp), testSession, src)
	if got := errcode.CodeOf(err); got != errcode.ImageRemoteNotInSession {
		t.Fatalf("code = %q (%v), want %q: a user message is plain text and shows no image", got, err, errcode.ImageRemoteNotInSession)
	}
}

// padTranscript appends n more notices after the items already stored, as one batch.
func padTranscript(t *testing.T, f *transcriptFixture, n int, firstSequence int64) {
	t.Helper()
	events := make([]*vendorstore.Event, 0, n)
	for i := range n {
		item := pageItem(i + 1)
		content, err := json.Marshal(item.Content)
		if err != nil {
			t.Fatal(err)
		}
		events = append(events, &vendorstore.Event{
			Type: vendorstore.TranscriptItemRecorded,
			Item: &vendorstore.Item{ID: item.ID, TurnID: item.TurnID, Kind: string(item.Kind), Metadata: storeMetadata(item.Metadata), Content: content},
		})
	}
	if _, err := f.store.AppendBatch(t.Context(), testSession, firstSequence, events); err != nil {
		t.Fatal(err)
	}
}

func TestReadRemoteImageServesAnImageTheRowsProjectedBeyondTheScan(t *testing.T) {
	t.Parallel()
	f, src := imageRig(t)
	recordMessage(t, f, transcript.AssistantMessage, "m1", "![pic]("+src+")")
	padTranscript(t, f, remoteImageScanItems+100, 3)
	// The message is older than the 2000 newest items, so the scan cannot find it.
	_, err := f.service.ReadRemoteImageFor(t.Context(), string(KindApp), testSession, src)
	if got := errcode.CodeOf(err); got != errcode.ImageRemoteNotInSession {
		t.Fatalf("before the projection: code = %q (%v)", got, err)
	}
	f.clock.Advance(imageDenyTTL + time.Second)
	// The rows projection annotates the image for the client, and the host remembers that.
	if _, err = f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession}); err != nil {
		t.Fatal(err)
	}
	img, err := f.service.ReadRemoteImageFor(t.Context(), string(KindApp), testSession, src)
	if err != nil || img.Width != 4 {
		t.Fatalf("after the projection: %+v, %v", img, err)
	}
	// The set is forgotten when the session closes; the scan alone cannot confirm the address again.
	f.service.UnregisterSession(testSession)
	_, err = f.service.ReadRemoteImageFor(t.Context(), string(KindApp), testSession, src)
	if got := errcode.CodeOf(err); got != errcode.ImageRemoteNotInSession {
		t.Fatalf("after the session closed: code = %q (%v)", got, err)
	}
}

func TestImageVerdictsAreBoundedAndPerSession(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(time.Date(2026, 12, 21, 0, 0, 0, 0, time.UTC))
	v := newImageVerdicts(clk)
	for i := range imageVerdictKeep + 5 {
		v.recordShown("a", "https://example.com/"+strconv.Itoa(i))
	}
	if shown, _ := v.lookup("a", "https://example.com/0"); shown {
		t.Fatal("the oldest address should have left the set")
	}
	if shown, _ := v.lookup("a", "https://example.com/"+strconv.Itoa(imageVerdictKeep+4)); !shown {
		t.Fatal("the newest address should stay")
	}
	if shown, _ := v.lookup("b", "https://example.com/"+strconv.Itoa(imageVerdictKeep+4)); shown {
		t.Fatal("a verdict is per session")
	}
	v.recordDenied("a", "https://example.com/no")
	if _, denied := v.lookup("a", "https://example.com/no"); !denied {
		t.Fatal("a denial should be remembered")
	}
	clk.Advance(imageDenyTTL + time.Second)
	if _, denied := v.lookup("a", "https://example.com/no"); denied {
		t.Fatal("a denial should expire")
	}
	v.recordShown("a", "https://example.com/yes")
	v.drop("a")
	if shown, _ := v.lookup("a", "https://example.com/yes"); shown {
		t.Fatal("a closed session keeps no verdicts")
	}
}
