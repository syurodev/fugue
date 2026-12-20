package client

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"strings"
	"sync"
	"syscall"

	"connectrpc.com/connect"

	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/host/v1/hostv1connect"
)

// errUnknownKind is the static cause behind a Hello with a kind the Host API
// does not define; it is wrapped, never constructed, at the call site.
var errUnknownKind = errors.New("client kind is not one the Host API defines")

// Kind is the client kind a Dial claims in its Hello (host-api §8). It is
// informational: the host authorizes by the connection's uid, never by the
// claim.
type Kind string

// The client kinds, mirroring hostv1.ClientKind.
const (
	KindTUI           Kind = "tui"
	KindCLI           Kind = "cli"
	KindApp           Kind = "app"
	KindAppBackground Kind = "app-background"
)

// proto maps the kind to the wire enum; an unknown kind is invalid rather
// than a guess, and the host rejects an unspecified kind.
func (k Kind) proto() (hostv1.ClientKind, error) {
	switch k {
	case KindTUI:
		return hostv1.ClientKind_CLIENT_KIND_TUI, nil
	case KindCLI:
		return hostv1.ClientKind_CLIENT_KIND_CLI, nil
	case KindApp:
		return hostv1.ClientKind_CLIENT_KIND_APP, nil
	case KindAppBackground:
		return hostv1.ClientKind_CLIENT_KIND_APP_BACKGROUND, nil
	default:
		return hostv1.ClientKind_CLIENT_KIND_UNSPECIFIED, fmt.Errorf("%w: %q", errUnknownKind, string(k))
	}
}

// Params are the Hello fields a client identifies itself with (host-api §8).
type Params struct {
	// Kind is the client kind; it must be one of the Kind constants.
	Kind Kind
	// Name is the client's product name, informational.
	Name string
	// Version is the client's own version, informational.
	Version string
	// APIVersions are the Host API versions the client supports, ascending,
	// most preferred last; the host picks the highest common one or rejects
	// the Hello with unsupported_version (Q-26 B).
	APIVersions []string
}

// Client is one leased connection to the host: Dial opened the dedicated
// HTTP/2 connection and said Hello on it. Its methods block; streams are
// driven by the caller. Close releases the transport and closes the underlying
// connection, ending the client lease even if a just-canceled stream is still
// draining in the transport.
type Client struct {
	hc   *http.Client
	base string
	mu   sync.Mutex
	conn net.Conn
}

// Dial connects to the host socket and says Hello, acquiring the lease.
// Everything a caller needs before this — finding the socket — comes from
// ReadHostFile. A socket nobody listens on, and one whose file is gone, fail
// with ErrHostNotRunning so a caller can retry; a Hello without a common API
// version fails with VersionMismatchError.
func Dial(ctx context.Context, socket string, p Params) (*Client, error) {
	return dial(ctx, socket, p, false)
}

// DialTrusted authenticates the local host before sending Hello.
func DialTrusted(ctx context.Context, socket string, p Params) (*Client, error) {
	return dial(ctx, socket, p, true)
}

func dial(ctx context.Context, socket string, p Params, trusted bool) (*Client, error) {
	kind, err := p.Kind.proto()
	if err != nil {
		return nil, err
	}
	c := &Client{
		base: "http://fugue",
	}
	c.hc = &http.Client{Transport: newTransport(socket, trusted, func(conn net.Conn) {
		c.mu.Lock()
		c.conn = conn
		c.mu.Unlock()
	})}
	svc := hostv1connect.NewHostServiceClient(c.hc, c.base)
	_, err = svc.Hello(ctx, connect.NewRequest(&hostv1.HelloRequest{
		ClientName:           p.Name,
		ClientVersion:        p.Version,
		SupportedApiVersions: p.APIVersions,
		ClientKind:           kind,
	}))
	if err != nil {
		c.Close()
		return nil, dialError(err)
	}
	return c, nil
}

// Subscribe opens a server-streaming subscription to one topic (host-api §6).
// A nil cursor starts from the topic's snapshot; a cursor the host can still
// catch up from skips the snapshot, and one it cannot is answered with a fresh
// snapshot. The stream lives while ctx does; Recv turns the wire messages into
// typed values and the stream's endings into typed errors. A stream abandoned
// before its end must be closed with Close, or its HTTP/2 stream holds the
// connection open (F5.2 review).
func (c *Client) Subscribe(ctx context.Context, topic string, cursor *Cursor) (*Stream, error) {
	req := connect.NewRequest(&hostv1.SubscribeRequest{Topic: topic})
	if cursor != nil {
		req.Msg.Cursor = &hostv1.EventCursor{
			Topic:         cursor.Topic,
			IncarnationId: cursor.Incarnation,
			Sequence:      cursor.Sequence,
		}
	}
	inner, err := hostv1connect.NewHostServiceClient(c.hc, c.base).Subscribe(ctx, req)
	if err != nil {
		return nil, fmt.Errorf("subscribe to %s: %w", topic, err)
	}
	return &Stream{inner: inner}, nil
}

// Counts reports the number of leased connections by kind.
type Counts struct{ TUI, CLI, App, AppBackground, Total uint32 }

// HostStatus describes the running host, its versions, incarnation and leases.
type HostStatus struct {
	HostVersion          string
	SupportedAPIVersions []string
	Incarnation          string
	Clients              Counts
}

// HostStatus asks the host for its status. It fails on a connection the host
// no longer considers helloed — one sign that the leased connection is gone.
func (c *Client) HostStatus(ctx context.Context) (HostStatus, error) {
	res, err := hostv1connect.NewHostServiceClient(c.hc, c.base).HostStatus(ctx, connect.NewRequest(&hostv1.HostStatusRequest{}))
	if err != nil {
		return HostStatus{}, fmt.Errorf("read the host status: %w", err)
	}
	return HostStatus{
		HostVersion:          res.Msg.GetHostVersion(),
		SupportedAPIVersions: res.Msg.GetSupportedApiVersions(),
		Incarnation:          res.Msg.GetIncarnationId(),
		Clients: Counts{
			TUI: res.Msg.GetClients().GetTui(), CLI: res.Msg.GetClients().GetCli(),
			App: res.Msg.GetClients().GetApp(), AppBackground: res.Msg.GetClients().GetAppBackground(),
			Total: res.Msg.GetClients().GetTotal(),
		},
	}, nil
}

// Shutdown asks the host to drain without forcing active work.
func (c *Client) Shutdown(ctx context.Context, commandID string) error {
	_, err := hostv1connect.NewHostServiceClient(c.hc, c.base).Shutdown(ctx, connect.NewRequest(&hostv1.ShutdownRequest{CommandId: commandID, Force: false}))
	if err != nil {
		return fmt.Errorf("request host shutdown: %w", err)
	}
	return nil
}

// AcquireHeavySlot waits for a §7 heavy-command semaphore slot and holds it
// until the returned HeavyLease is released or the host ends the stream.
func (c *Client) AcquireHeavySlot(ctx context.Context) (*HeavyLease, error) {
	stream, err := hostv1connect.NewHostServiceClient(c.hc, c.base).AcquireHeavySlot(
		ctx,
		connect.NewRequest(&hostv1.AcquireHeavySlotRequest{}),
	)
	if err != nil {
		return nil, fmt.Errorf("open heavy command slot stream: %w", err)
	}
	return waitHeavyGrant(stream, func(m *hostv1.AcquireHeavySlotResponse) bool {
		return m.GetAcquired()
	})
}

// Close releases the transport state and closes the leased socket connection.
// Calling Close after closing canceled streams guarantees the socket does not
// linger idle while HTTP/2 finishes tearing down stream state.
func (c *Client) Close() {
	c.hc.CloseIdleConnections()
	c.mu.Lock()
	conn := c.conn
	c.conn = nil
	c.mu.Unlock()
	if conn != nil {
		if err := conn.Close(); err != nil && !errors.Is(err, net.ErrClosed) {
			return
		}
	}
}

// newTransport builds the dedicated connection's transport: unencrypted
// HTTP/2 over the unix socket, one connection at most, and no idle timeout —
// the lease rides this connection and must survive arbitrary idle periods
// (host-api §3, F5.1). The dial succeeds at most once: after the Client's
// connection is established, any further dial attempt returns
// ErrDisconnected without touching the socket, so a dropped lease surfaces as
// "disconnected" and never as a silent new connection the host has not
// helloed.
func newTransport(socket string, trusted bool, onConn func(net.Conn)) *http.Transport {
	var protos http.Protocols
	protos.SetUnencryptedHTTP2(true)
	var dialMu sync.Mutex
	dialed := false
	return &http.Transport{
		DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
			dialMu.Lock()
			defer dialMu.Unlock()
			if dialed {
				return nil, fmt.Errorf("the Client owns one connection: %w", ErrDisconnected)
			}
			var conn net.Conn
			var err error
			if trusted {
				conn, err = dialTrustedSocket(ctx, socket)
			} else {
				conn, err = (&net.Dialer{}).DialContext(ctx, "unix", socket)
			}
			if err != nil {
				return nil, fmt.Errorf("dial the host socket: %w", err)
			}
			dialed = true
			if onConn != nil {
				onConn(conn)
			}
			return conn, nil
		},
		Protocols:       &protos,
		MaxConnsPerHost: 1,
		IdleConnTimeout: 0,
	}
}

// dialError classifies a failed Hello. A transport failure whose cause is a
// missing socket file or a socket nobody accepts on is ErrHostNotRunning. A
// host that hangs up or resets the connection during the probe is
// ErrHostUnavailable: it was reached, so it is not proof that no host is
// alive. A host rejection of the version negotiation is VersionMismatchError;
// anything else passes through as the connect error it already is.
func dialError(err error) error {
	if connect.CodeOf(err) == connect.CodeFailedPrecondition {
		if mismatch, ok := versionMismatch(err); ok {
			return mismatch
		}
	}
	if hostAbsent(err) {
		return fmt.Errorf("dial the host socket: %w: %w", ErrHostNotRunning, err)
	}
	if hostHungUp(err) {
		return fmt.Errorf("dial the host socket: %w: %w", ErrHostUnavailable, err)
	}
	return err
}

// h2NotEstablished is the HTTP/2 transport's text for a connection that closed
// before its first frame. The error is unexported and has no errno; a test
// pins this text against the Go toolchain's source.
const h2NotEstablished = "http2: client conn could not be established"

// hostAbsent reports no socket file or no acceptor behind it.
func hostAbsent(err error) bool {
	return errors.Is(err, syscall.ENOENT) || errors.Is(err, syscall.ECONNREFUSED)
}

// hostHungUp reports a connection that was accepted and then dropped before a
// reply. Trust failures are decided before the dial and never reach this.
func hostHungUp(err error) bool {
	if errors.Is(err, io.EOF) || errors.Is(err, io.ErrUnexpectedEOF) ||
		errors.Is(err, syscall.ECONNRESET) || errors.Is(err, syscall.EPIPE) {
		return true
	}
	return strings.Contains(err.Error(), h2NotEstablished)
}

// versionMismatch extracts the host's unsupported_version detail (Q-26 B):
// the detail is the only place the host names its versions on a rejection.
func versionMismatch(err error) (*VersionMismatchError, bool) {
	var cerr *connect.Error
	if !errors.As(err, &cerr) {
		return nil, false
	}
	for _, d := range cerr.Details() {
		msg, derr := d.Value()
		if derr != nil {
			continue
		}
		detail, ok := msg.(*hostv1.ErrorDetail)
		if !ok || !strings.EqualFold(detail.GetCode(), "unsupported_version") {
			continue
		}
		return &VersionMismatchError{HostAPIVersions: detail.GetSupportedApiVersions()}, true
	}
	return nil, false
}
