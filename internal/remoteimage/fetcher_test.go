package remoteimage

import (
	"bytes"
	"context"
	"crypto/x509"
	"encoding/binary"
	"errors"
	"fmt"
	"hash/crc32"
	"image"
	"image/png"
	"net/http"
	"net/http/httptest"
	"net/netip"
	"net/url"
	"strconv"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
)

const testHost = "example.com"

// fakeResolver answers every name from a table; a name it does not know fails.
type fakeResolver map[string]netip.Addr

func (r fakeResolver) LookupNetIP(_ context.Context, _, host string) ([]netip.Addr, error) {
	if addr, ok := r[host]; ok {
		return []netip.Addr{addr}, nil
	}
	return nil, fmt.Errorf("%w: %q", errNoSuchHost, host)
}

var errNoSuchHost = errors.New("no such host")

func loopback() netip.Addr { return netip.MustParseAddr("127.0.0.1") }

func onlyLoopback(addr netip.Addr) bool { return addr.IsLoopback() }

// rigTimeout is far past any fetch on a loaded runner: only TestFetchTimesOut is about the deadline. Every
// other test reads up to MaxBytes over TLS under -race, which takes seconds of wall time on a busy machine,
// and a short deadline there answers "took too long" before the answer under test.
const rigTimeout = time.Minute

// rig is a TLS server on loopback, reached as https://example.com:PORT. A fetcher built from newFetcher may dial
// loopback (the test's AllowAddr); the production policy is exercised with allow == nil.
type rig struct {
	server *httptest.Server
	clock  *clock.Fake
	hits   atomic.Int32
}

func newRig(t *testing.T, handler http.HandlerFunc) *rig {
	t.Helper()
	r := &rig{clock: clock.NewFake(time.Date(2026, 12, 21, 9, 0, 0, 0, time.UTC))}
	r.server = httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, req *http.Request) {
		r.hits.Add(1)
		handler(w, req)
	}))
	t.Cleanup(r.server.Close)
	return r
}

func (r *rig) url(t *testing.T, path string) string {
	t.Helper()
	u, err := url.Parse(r.server.URL)
	if err != nil {
		t.Fatal(err)
	}
	return "https://" + testHost + ":" + u.Port() + path
}

func (r *rig) fetcher(allow func(netip.Addr) bool, extra fakeResolver) *Fetcher {
	pool := x509.NewCertPool()
	pool.AddCert(r.server.Certificate())
	resolver := fakeResolver{testHost: loopback()}
	for name, addr := range extra {
		resolver[name] = addr
	}
	return New(&Options{Clock: r.clock, Resolver: resolver, AllowAddr: allow, RootCAs: pool, Timeout: rigTimeout})
}

func pngBytes(t *testing.T, w, h int) []byte {
	t.Helper()
	var buf bytes.Buffer
	if err := png.Encode(&buf, image.NewGray(image.Rect(0, 0, w, h))); err != nil {
		t.Fatal(err)
	}
	return buf.Bytes()
}

// pngHeader is a PNG signature and header chunk only, with any size; the host reads nothing more.
func pngHeader(w, h uint32) []byte {
	ihdr := binary.BigEndian.AppendUint32(nil, w)
	ihdr = binary.BigEndian.AppendUint32(ihdr, h)
	ihdr = append(ihdr, 8, 0, 0, 0, 0)
	body := append([]byte("IHDR"), ihdr...)
	out := append([]byte("\x89PNG\r\n\x1a\n"), binary.BigEndian.AppendUint32(nil, 13)...)
	out = append(out, body...)
	return binary.BigEndian.AppendUint32(out, crc32.ChecksumIEEE(body))
}

func serve(body []byte) http.HandlerFunc {
	return func(w http.ResponseWriter, _ *http.Request) {
		if _, err := w.Write(body); err != nil {
			return
		}
	}
}

func wantCode(t *testing.T, err error, want errcode.Code) {
	t.Helper()
	if got := errcode.CodeOf(err); err == nil || got != want {
		t.Fatalf("error = %v (code %q), want code %q", err, got, want)
	}
}

func TestFetchReturnsTheImageAndCachesIt(t *testing.T) {
	t.Parallel()
	data := pngBytes(t, 3, 2)
	r := newRig(t, serve(data))
	f := r.fetcher(onlyLoopback, nil)
	img, err := f.Fetch(t.Context(), "s1", r.url(t, "/a.png"))
	if err != nil {
		t.Fatal(err)
	}
	if img.MediaType != "image/png" || img.Width != 3 || img.Height != 2 || !bytes.Equal(img.Data, data) {
		t.Fatalf("image = %s %dx%d", img.MediaType, img.Width, img.Height)
	}
	if again, err := f.Fetch(t.Context(), "s1", r.url(t, "/a.png")); err != nil || again.Width != 3 {
		t.Fatalf("cached fetch = %+v, %v", again, err)
	}
	if hits := r.hits.Load(); hits != 1 {
		t.Fatalf("server hits = %d, want 1 (the second read comes from the cache)", hits)
	}
	r.clock.Advance(cacheTTL + time.Second)
	if _, err := f.Fetch(t.Context(), "s1", r.url(t, "/a.png")); err != nil || r.hits.Load() != 2 {
		t.Fatalf("after the TTL the image is fetched again: hits = %d, %v", r.hits.Load(), err)
	}
}

func TestFetchSendsNothingOfTheUser(t *testing.T) {
	t.Parallel()
	var header http.Header
	r := newRig(t, func(w http.ResponseWriter, req *http.Request) {
		header = req.Header.Clone()
		serve(pngBytes(t, 1, 1))(w, req)
	})
	if _, err := r.fetcher(onlyLoopback, nil).Fetch(t.Context(), "s", r.url(t, "/a.png")); err != nil {
		t.Fatal(err)
	}
	if header.Get("User-Agent") != userAgent || header.Get("Cookie") != "" || header.Get("Authorization") != "" || header.Get("Referer") != "" {
		t.Fatalf("request headers = %v, want a fixed user agent and nothing of the user", header)
	}
}

func TestFetchSendsNoRefererOnARedirectHop(t *testing.T) {
	t.Parallel()
	var hop http.Header
	var r *rig
	r = newRig(t, func(w http.ResponseWriter, req *http.Request) {
		if req.URL.Path == "/start" {
			http.Redirect(w, req, r.url(t, "/final.png"), http.StatusFound)
			return
		}
		hop = req.Header.Clone()
		serve(pngBytes(t, 1, 1))(w, req)
	})
	if _, err := r.fetcher(onlyLoopback, nil).Fetch(t.Context(), "s", r.url(t, "/start?token=SECRET")); err != nil {
		t.Fatal(err)
	}
	if hop.Get("Referer") != "" || hop.Get("Origin") != "" || hop.Get("User-Agent") != userAgent {
		t.Fatalf("redirect hop headers = %v, want no Referer or Origin", hop)
	}
}

func TestFetchRefusesAPrivateAddressAfterDNS(t *testing.T) {
	t.Parallel()
	r := newRig(t, serve(pngBytes(t, 1, 1)))
	// The production policy: the name looks public but resolves to a private, loopback or mapped address.
	for name, addr := range map[string]string{
		"private": "10.1.2.3", "loopback": "127.0.0.1", "linklocal": "169.254.169.254", "cgnat": "100.64.0.1",
		"unspecified": "0.0.0.0", "mapped": "::ffff:10.0.0.1", "nat64": "64:ff9b::a00:1", "ula": "fd00::1", "v6loop": "::1",
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			f := r.fetcher(nil, fakeResolver{"rebind.example.com": netip.MustParseAddr(addr)})
			u := strings.Replace(r.url(t, "/a.png"), testHost, "rebind.example.com", 1)
			_, err := f.Fetch(t.Context(), "s", u)
			wantCode(t, err, errcode.ImageRemoteBlocked)
		})
	}
	if r.hits.Load() != 0 {
		t.Fatalf("the server was reached %d times, want 0", r.hits.Load())
	}
}

func TestFetchRefusesWhatUrlpolicyRefuses(t *testing.T) {
	t.Parallel()
	r := newRig(t, serve(pngBytes(t, 1, 1)))
	f := r.fetcher(onlyLoopback, nil)
	for name, raw := range map[string]string{
		"http":       strings.Replace(r.url(t, "/a.png"), "https://", "http://", 1),
		"loopback":   "https://127.0.0.1/a.png",
		"private":    "https://192.168.0.9/a.png",
		"localhost":  "https://localhost/a.png",
		"userinfo":   (&url.URL{Scheme: "https", User: url.UserPassword("u", "p"), Host: testHost, Path: "/a.png"}).String(),
		"data":       "data:image/png;base64,AAAA",
		"empty":      "",
		"file":       "file:///etc/passwd",
		"decimal ip": "https://2130706433/a.png",
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			_, err := f.Fetch(t.Context(), "s", raw)
			wantCode(t, err, errcode.ImageRemoteBlocked)
		})
	}
	if r.hits.Load() != 0 {
		t.Fatalf("the server was reached %d times, want 0", r.hits.Load())
	}
}

func redirectTo(target string) http.HandlerFunc {
	return func(w http.ResponseWriter, req *http.Request) {
		http.Redirect(w, req, target, http.StatusFound)
	}
}

func TestFetchChecksEveryRedirect(t *testing.T) {
	t.Parallel()
	cases := map[string]string{
		"to a private literal":  "https://10.0.0.5/a.png",
		"to a loopback literal": "https://127.0.0.1:1/a.png",
		"to http":               "http://example.com/a.png",
		"to an internal name":   "https://db.internal/a.png",
	}
	for name, target := range cases {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			r := newRig(t, redirectTo(target))
			_, err := r.fetcher(onlyLoopback, nil).Fetch(t.Context(), "s", r.url(t, "/a.png"))
			wantCode(t, err, errcode.ImageRemoteBlocked)
		})
	}
	t.Run("to a name that resolves to a private address", func(t *testing.T) {
		t.Parallel()
		r := newRig(t, nil)
		r.server.Config.Handler = http.HandlerFunc(func(w http.ResponseWriter, req *http.Request) {
			http.Redirect(w, req, strings.Replace(r.url(t, "/b.png"), testHost, "evil.example.com", 1), http.StatusFound)
		})
		f := r.fetcher(onlyLoopback, fakeResolver{"evil.example.com": netip.MustParseAddr("10.0.0.5")})
		_, err := f.Fetch(t.Context(), "s", r.url(t, "/a.png"))
		wantCode(t, err, errcode.ImageRemoteBlocked)
	})
}

func TestFetchFollowsAtMostThreeRedirects(t *testing.T) {
	t.Parallel()
	data := pngBytes(t, 1, 1)
	for hops, wantOK := range map[int]bool{3: true, 4: false} {
		t.Run(fmt.Sprintf("%d redirects", hops), func(t *testing.T) {
			t.Parallel()
			var r *rig
			r = newRig(t, func(w http.ResponseWriter, req *http.Request) {
				var n int
				if _, err := fmt.Sscanf(req.URL.Path, "/hop/%d", &n); err == nil && n < hops {
					http.Redirect(w, req, r.url(t, fmt.Sprintf("/hop/%d", n+1)), http.StatusFound)
					return
				}
				serve(data)(w, req)
			})
			_, err := r.fetcher(onlyLoopback, nil).Fetch(t.Context(), "s", r.url(t, "/hop/0"))
			if wantOK && err != nil {
				t.Fatalf("%d redirects: %v", hops, err)
			}
			if !wantOK {
				wantCode(t, err, errcode.ImageRemoteBlocked)
			}
		})
	}
}

func TestFetchRefusesBadBodies(t *testing.T) {
	t.Parallel()
	cases := map[string]struct {
		handler http.HandlerFunc
		want    errcode.Code
	}{
		// Without the header the server would send this chunked, and the declared-size check would never run.
		// The body is never written: the refusal comes from the header alone.
		"oversize with a length": {func(w http.ResponseWriter, _ *http.Request) {
			w.Header().Set("Content-Length", strconv.Itoa(MaxBytes+1))
			w.WriteHeader(http.StatusOK)
		}, errcode.ImageTooLarge},
		"oversize chunked": {func(w http.ResponseWriter, _ *http.Request) {
			if flusher, ok := w.(http.Flusher); ok {
				flusher.Flush()
			}
			// Exactly one byte over the cap: the boundary of the read-side size check.
			chunk := make([]byte, 1<<20)
			for left := MaxBytes + 1; left > 0; left -= len(chunk) {
				if _, err := w.Write(chunk[:min(left, len(chunk))]); err != nil {
					return
				}
			}
		}, errcode.ImageTooLarge},
		"oversize side":   {serve(pngHeader(16385, 10)), errcode.ImageTooLarge},
		"oversize pixels": {serve(pngHeader(10000, 10000)), errcode.ImageTooLarge},
		"html":            {serve([]byte("<html><body>hi</body></html>")), errcode.ImageUnsupportedType},
		"svg": {func(w http.ResponseWriter, _ *http.Request) {
			w.Header().Set("Content-Type", "image/png") // the type comes from the bytes, not from this
			if _, err := w.Write([]byte(`<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"></svg>`)); err != nil {
				return
			}
		}, errcode.ImageUnsupportedType},
		"empty":      {serve(nil), errcode.ImageUnsupportedType},
		"not found":  {func(w http.ResponseWriter, _ *http.Request) { w.WriteHeader(http.StatusNotFound) }, errcode.ImageRemoteFailed},
		"server err": {func(w http.ResponseWriter, _ *http.Request) { w.WriteHeader(http.StatusBadGateway) }, errcode.ImageRemoteFailed},
	}
	for name, c := range cases {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			r := newRig(t, c.handler)
			_, err := r.fetcher(onlyLoopback, nil).Fetch(t.Context(), "s", r.url(t, "/a"))
			wantCode(t, err, c.want)
		})
	}
}

func TestFetchTimesOut(t *testing.T) {
	t.Parallel()
	r := newRig(t, func(_ http.ResponseWriter, req *http.Request) { <-req.Context().Done() })
	pool := x509.NewCertPool()
	pool.AddCert(r.server.Certificate())
	f := New(&Options{Clock: r.clock, Resolver: fakeResolver{testHost: loopback()}, AllowAddr: onlyLoopback, RootCAs: pool, Timeout: 150 * time.Millisecond})
	_, err := f.Fetch(t.Context(), "s", r.url(t, "/slow"))
	wantCode(t, err, errcode.ImageRemoteFailed)
}

func TestFetchHonoursACancelledCaller(t *testing.T) {
	t.Parallel()
	r := newRig(t, func(_ http.ResponseWriter, req *http.Request) { <-req.Context().Done() })
	ctx, cancel := context.WithCancel(t.Context())
	time.AfterFunc(100*time.Millisecond, cancel)
	_, err := r.fetcher(onlyLoopback, nil).Fetch(ctx, "s", r.url(t, "/slow"))
	wantCode(t, err, errcode.Canceled)
}

func TestFetchLimitsFetchesPerSession(t *testing.T) {
	t.Parallel()
	r := newRig(t, serve(pngBytes(t, 1, 1)))
	f := r.fetcher(onlyLoopback, nil)
	for i := range rateMax {
		if _, err := f.Fetch(t.Context(), "busy", r.url(t, fmt.Sprintf("/%d.png", i))); err != nil {
			t.Fatalf("fetch %d: %v", i, err)
		}
	}
	_, err := f.Fetch(t.Context(), "busy", r.url(t, "/over.png"))
	wantCode(t, err, errcode.ImageRemoteRateLimited)
	if _, err := f.Fetch(t.Context(), "calm", r.url(t, "/over.png")); err != nil {
		t.Fatalf("another session is not limited: %v", err)
	}
	if _, err := f.Fetch(t.Context(), "busy", r.url(t, "/3.png")); err != nil {
		t.Fatalf("a cached image costs no fetch: %v", err)
	}
	r.clock.Advance(rateWindow)
	if _, err := f.Fetch(t.Context(), "busy", r.url(t, "/later.png")); err != nil {
		t.Fatalf("the window passed: %v", err)
	}
}

func TestControlRefusesEveryBlockedRange(t *testing.T) {
	t.Parallel()
	f := New(&Options{Clock: clock.NewFake(time.Time{})})
	for _, addr := range []string{
		"127.0.0.1:443", "10.0.0.1:443", "172.16.0.1:443", "192.168.1.1:443", "169.254.169.254:443", "100.64.0.1:443",
		"224.0.0.1:443", "0.0.0.0:443", "0.1.2.3:443", "[::1]:443", "[::]:443", "[fe80::1]:443", "[fc00::1]:443",
		"[ff02::1]:443", "[::ffff:127.0.0.1]:443", "[::ffff:10.0.0.1]:443", "[64:ff9b::7f00:1]:443", "[2002:7f00:1::]:443", "garbage",
	} {
		if err := f.control("tcp", addr, nil); err == nil {
			t.Errorf("control(%q) allowed a blocked address", addr)
		}
	}
	for _, addr := range []string{"93.184.216.34:443", "[2606:2800:220:1:248:1893:25c8:1946]:443"} {
		if err := f.control("tcp", addr, nil); err != nil {
			t.Errorf("control(%q) = %v, want allowed", addr, err)
		}
	}
}

func TestCacheStaysWithinItsBounds(t *testing.T) {
	t.Parallel()
	c := newCache(clock.NewFake(time.Date(2026, 12, 21, 0, 0, 0, 0, time.UTC)))
	for i := range cacheMaxEntries + 10 {
		c.put(strconv.Itoa(i), &Image{Data: []byte{1}})
	}
	if c.order.Len() != cacheMaxEntries {
		t.Fatalf("entries = %d, want %d", c.order.Len(), cacheMaxEntries)
	}
	if _, ok := c.get("0"); ok {
		t.Fatal("the oldest entry should be gone")
	}
	if _, ok := c.get("73"); !ok {
		t.Fatal("the newest entry should stay")
	}
	big := &Image{Data: make([]byte, cacheMaxBytes/2+1)}
	c.put("big1", big)
	c.put("big2", big)
	if c.bytes > cacheMaxBytes {
		t.Fatalf("bytes = %d, over the %d cap", c.bytes, cacheMaxBytes)
	}
	if _, ok := c.get("big2"); !ok {
		t.Fatal("the newest big entry should stay")
	}
	c.put("huge", &Image{Data: make([]byte, cacheMaxBytes+1)})
	if _, ok := c.get("huge"); ok {
		t.Fatal("an entry over the whole cap is not kept")
	}
}

func TestFetchRemembersAFailureBriefly(t *testing.T) {
	t.Parallel()
	r := newRig(t, func(w http.ResponseWriter, _ *http.Request) { w.WriteHeader(http.StatusNotFound) })
	f := r.fetcher(onlyLoopback, nil)
	for range 3 {
		_, err := f.Fetch(t.Context(), "s", r.url(t, "/missing.png"))
		wantCode(t, err, errcode.ImageRemoteFailed)
	}
	if hits := r.hits.Load(); hits != 1 {
		t.Fatalf("server hits = %d, want 1 (the failure is remembered)", hits)
	}
	r.clock.Advance(failureTTL + time.Second)
	_, err := f.Fetch(t.Context(), "s", r.url(t, "/missing.png"))
	wantCode(t, err, errcode.ImageRemoteFailed)
	if hits := r.hits.Load(); hits != 2 {
		t.Fatalf("server hits = %d, want 2 after the failure expired", hits)
	}
}

func TestFetchSharesOneFetchBetweenCallers(t *testing.T) {
	t.Parallel()
	release := make(chan struct{})
	r := newRig(t, func(w http.ResponseWriter, req *http.Request) {
		<-release
		serve(pngBytes(t, 2, 2))(w, req)
	})
	t.Cleanup(func() { closeOnce(release) })
	f := r.fetcher(onlyLoopback, nil)
	const callers = 5
	results := make(chan error, callers)
	for i := range callers {
		supervise.Go(t.Context(), "fetch-"+strconv.Itoa(i), func(ctx context.Context) error {
			_, err := f.Fetch(ctx, "s", r.url(t, "/same.png"))
			results <- err
			return nil
		})
	}
	// A caller that comes after the leader finished reads the cache, so the count is 1 either way.
	testutil.Spin(t, "the leader reaching the server", func() bool { return r.hits.Load() > 0 })
	closeOnce(release)
	for range callers {
		if err := <-results; err != nil {
			t.Fatal(err)
		}
	}
	if hits := r.hits.Load(); hits != 1 {
		t.Fatalf("server hits = %d, want 1 for %d callers", hits, callers)
	}
}

func TestFetchTurnsAwayWhenNoSlotFrees(t *testing.T) {
	t.Parallel()
	release := make(chan struct{})
	r := newRig(t, func(w http.ResponseWriter, req *http.Request) {
		<-release
		serve(pngBytes(t, 1, 1))(w, req)
	})
	t.Cleanup(func() { closeOnce(release) }) // runs before the server's own cleanup, which waits for the handlers
	pool := x509.NewCertPool()
	pool.AddCert(r.server.Certificate())
	// A timeout longer than the slot wait, so the four fetches still hold their slots when the fifth is turned away.
	f := New(&Options{Clock: r.clock, Resolver: fakeResolver{testHost: loopback()}, AllowAddr: onlyLoopback, RootCAs: pool, Timeout: 30 * time.Second})
	done := make(chan error, MaxConcurrent)
	for i := range MaxConcurrent {
		supervise.Go(t.Context(), "busy-"+strconv.Itoa(i), func(ctx context.Context) error {
			_, err := f.Fetch(ctx, "s", r.url(t, "/busy/"+strconv.Itoa(i)))
			done <- err
			return nil
		})
	}
	testutil.Spin(t, "every slot being taken", func() bool { return int(r.hits.Load()) >= MaxConcurrent })
	_, err := f.Fetch(t.Context(), "s", r.url(t, "/one-too-many.png"))
	wantCode(t, err, errcode.ImageRemoteRateLimited)
	closeOnce(release)
	for range MaxConcurrent {
		if err := <-done; err != nil {
			t.Fatal(err)
		}
	}
}

func TestFetchKeepsAnExactSizeCopy(t *testing.T) {
	t.Parallel()
	data := pngBytes(t, 3, 3)
	r := newRig(t, serve(data))
	img, err := r.fetcher(onlyLoopback, nil).Fetch(t.Context(), "s", r.url(t, "/a.png"))
	if err != nil {
		t.Fatal(err)
	}
	if cap(img.Data) != len(img.Data) {
		t.Fatalf("cap = %d, len = %d, want an exact-size slice", cap(img.Data), len(img.Data))
	}
}

// closeOnce closes a release channel that a cleanup may also close.
func closeOnce(ch chan struct{}) {
	select {
	case <-ch:
	default:
		close(ch)
	}
}
