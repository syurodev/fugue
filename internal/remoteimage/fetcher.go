package remoteimage

import (
	"context"
	"crypto/tls"
	"crypto/x509"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/netip"
	"time"

	"github.com/syurodev/fugue/internal/imagehdr"
	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/urlpolicy"
)

const (
	// Timeout is the longest one fetch takes: connect, redirects and the body together.
	Timeout = 10 * time.Second
	// MaxBytes is the largest body read (10 MiB), the same cap as a local image.
	MaxBytes = 10 << 20
	// MaxRedirects is how many redirects one fetch follows.
	MaxRedirects = 3
	// MaxConcurrent is how many fetches run at once in the host.
	MaxConcurrent = 4
	// slotWait is how long a fetch waits for one of the MaxConcurrent slots before it is turned away.
	slotWait = 2 * time.Second

	userAgent = "Fugue-ImageProxy/1"
	accept    = "image/png,image/jpeg,image/gif,image/webp"
)

// Image is a fetched image: its bytes, type read from them, and size read from the header.
type Image struct {
	Data      []byte
	MediaType string
	Width     int
	Height    int
}

// Resolver looks up the addresses of a host name; *net.Resolver is one.
type Resolver interface {
	LookupNetIP(ctx context.Context, network, host string) ([]netip.Addr, error)
}

// Options are the ports of a Fetcher. Only Clock is required; the zero value of every other field is the
// production setting. The other fields exist so a test can reach a loopback server while production keeps
// refusing loopback.
type Options struct {
	Clock clock.Clock
	// Resolver looks up host names; nil uses the system resolver.
	Resolver Resolver
	// AllowAddr decides, on the final address of a connection, whether it may be dialled; nil refuses what
	// urlpolicy.IsBlockedAddress refuses.
	AllowAddr func(netip.Addr) bool
	// RootCAs are the trusted roots; nil uses the system roots.
	RootCAs *x509.CertPool
	// Timeout overrides the 10 second total; zero keeps it.
	Timeout time.Duration
}

// Fetcher is the remote image proxy. It is safe for concurrent use.
type Fetcher struct {
	opts   Options
	client *http.Client
	cache  *cache
	limit  *limiter
	slots  chan struct{}
	flight flight
}

// New builds a Fetcher.
func New(opts *Options) *Fetcher {
	o := *opts
	if o.Resolver == nil {
		o.Resolver = net.DefaultResolver
	}
	if o.AllowAddr == nil {
		o.AllowAddr = func(addr netip.Addr) bool { return !urlpolicy.IsBlockedAddress(addr) }
	}
	if o.Timeout <= 0 {
		o.Timeout = Timeout
	}
	f := &Fetcher{opts: o, cache: newCache(o.Clock), limit: newLimiter(o.Clock), slots: make(chan struct{}, MaxConcurrent), flight: flight{calls: map[string]*call{}}}
	f.client = &http.Client{
		Transport: &http.Transport{
			// No proxy: a proxy from the environment would connect on the host's behalf, past the address check.
			Proxy:               nil,
			DialContext:         f.dial,
			TLSClientConfig:     &tls.Config{MinVersion: tls.VersionTLS12, RootCAs: o.RootCAs},
			ForceAttemptHTTP2:   true,
			DisableKeepAlives:   true,
			TLSHandshakeTimeout: o.Timeout,
		},
		CheckRedirect: checkRedirect,
		// No Jar: no cookie is stored or sent.
		Jar: nil,
	}
	return f
}

// Fetch returns the image at rawURL for the session. The caller has already decided that a message of the
// session shows this address; Fetch decides on the address again and on everything the network returns.
func (f *Fetcher) Fetch(ctx context.Context, session, rawURL string) (*Image, error) {
	if !urlpolicy.IsPublicHTTPSURL(rawURL) {
		return nil, errcode.New(errcode.ImageRemoteBlocked, "only a public https image address is fetched")
	}
	if img, ok := f.cache.get(rawURL); ok {
		return img, nil
	}
	if err, ok := f.cache.failure(rawURL); ok {
		return nil, err
	}
	return f.flight.do(ctx, rawURL, func() (*Image, error) { return f.fetchOnce(ctx, session, rawURL) })
}

// fetchOnce is the one network fetch for an address that several callers may be waiting for. A failure is
// remembered briefly, so a broken address is not asked again and again; a caller's own cancel is not.
func (f *Fetcher) fetchOnce(ctx context.Context, session, rawURL string) (*Image, error) {
	if !f.limit.allow(session) {
		return nil, errcode.New(errcode.ImageRemoteRateLimited, "too many remote images were fetched; try again shortly")
	}
	img, err := f.fetch(ctx, rawURL)
	if err != nil {
		if ctx.Err() == nil {
			f.cache.putFailure(rawURL, err)
		}
		return nil, err
	}
	f.cache.put(rawURL, img)
	return img, nil
}

func (f *Fetcher) fetch(ctx context.Context, rawURL string) (*Image, error) {
	wait, stop := context.WithTimeout(ctx, slotWait)
	defer stop()
	select {
	case f.slots <- struct{}{}:
		defer func() { <-f.slots }()
	case <-wait.Done():
		if ctx.Err() != nil {
			return nil, fmt.Errorf("wait for a fetch slot: %w", ctx.Err())
		}
		return nil, errcode.New(errcode.ImageRemoteRateLimited, "the host is busy fetching images; try again shortly")
	}
	ctx, cancel := context.WithTimeout(ctx, f.opts.Timeout)
	defer cancel()
	raw, err := f.download(ctx, rawURL)
	if err != nil {
		return nil, err
	}
	return inspect(raw)
}

func (f *Fetcher) download(ctx context.Context, rawURL string) ([]byte, error) {
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, rawURL, http.NoBody)
	if err != nil {
		return nil, errcode.New(errcode.ImageRemoteBlocked, "the image address is not valid")
	}
	req.Header.Set("User-Agent", userAgent)
	req.Header.Set("Accept", accept)
	resp, err := f.client.Do(req)
	if err != nil {
		return nil, requestError(ctx, err)
	}
	defer func() {
		// The body is closed on the way out; its close error changes no outcome.
		if closeErr := resp.Body.Close(); closeErr != nil {
			return
		}
	}()
	if resp.StatusCode != http.StatusOK {
		return nil, errcode.New(errcode.ImageRemoteFailed, "the image server did not return the image")
	}
	if resp.ContentLength > MaxBytes {
		return nil, errcode.New(errcode.ImageTooLarge, "the image exceeds the 10 MiB limit")
	}
	raw, err := io.ReadAll(io.LimitReader(resp.Body, MaxBytes+1))
	if err != nil {
		return nil, requestError(ctx, err)
	}
	if len(raw) > MaxBytes {
		return nil, errcode.New(errcode.ImageTooLarge, "the image exceeds the 10 MiB limit")
	}
	return raw, nil
}

// requestError maps a transport failure onto a public code. A refused address and a refused redirect are
// "blocked"; a timeout and every other failure is "failed", with no address or cause in the message.
func requestError(ctx context.Context, err error) error {
	switch {
	case errors.Is(err, errBlockedAddress), errors.Is(err, errBlockedRedirect):
		return errcode.New(errcode.ImageRemoteBlocked, "the image address or a redirect leads to a host that is not public")
	case errors.Is(ctx.Err(), context.DeadlineExceeded):
		return errcode.New(errcode.ImageRemoteFailed, "the image server took too long")
	case errors.Is(ctx.Err(), context.Canceled):
		return fmt.Errorf("fetch the image: %w", ctx.Err())
	default:
		return errcode.New(errcode.ImageRemoteFailed, "the image could not be fetched")
	}
}

// exactCopy copies raw to a slice whose capacity is its length.
func exactCopy(raw []byte) []byte {
	out := make([]byte, len(raw))
	copy(out, raw)
	return out
}

// inspect judges the bytes: type from the bytes, size from the header, both capped.
func inspect(raw []byte) (*Image, error) {
	info, err := imagehdr.Inspect(raw)
	switch {
	case errors.Is(err, imagehdr.ErrTooLarge):
		return nil, errcode.New(errcode.ImageTooLarge, "the image dimensions exceed the limit")
	case err != nil:
		return nil, errcode.New(errcode.ImageUnsupportedType, "the file is not a PNG, JPEG, GIF or WebP image")
	}
	// An exact-size copy: the read buffer may be much larger than the image, and the cache keeps it a while.
	return &Image{Data: exactCopy(raw), MediaType: info.MediaType, Width: info.Width, Height: info.Height}, nil
}

// errBlockedRedirect and errBlockedAddress are the internal reasons behind ImageRemoteBlocked.
var (
	errBlockedRedirect = errors.New("remoteimage: redirect refused")
	errBlockedAddress  = errors.New("remoteimage: address refused")
)

// checkRedirect follows at most MaxRedirects and only to a public https address, so a redirect to http, to a
// private address literal or to an internal name ends the fetch. A host name that resolves to a private
// address is stopped later, at the dial.
func checkRedirect(req *http.Request, via []*http.Request) error {
	if len(via) > MaxRedirects || !urlpolicy.IsPublicHTTPSURL(req.URL.String()) {
		return errBlockedRedirect
	}
	// The client adds the previous address as Referer on a hop; a token in the first address would leak to
	// the next host.
	req.Header.Del("Referer")
	req.Header.Del("Origin")
	return nil
}
