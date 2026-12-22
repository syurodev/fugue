package apiclient

import (
	"context"
	"crypto/tls"
	"net"
	"net/http"
	"time"
)

// track remembers a dialed socket so that abort can end it.
func (c *httpConn) track(sock net.Conn) {
	c.mu.Lock()
	aborted := c.aborted
	if !aborted {
		c.sockets = append(c.sockets, sock)
	}
	c.mu.Unlock()
	if aborted {
		closeQuietly(sock)
	}
}

// abort closes every socket of this exchange; no other exchange uses them. Cancelling the
// context or closing the response is not enough: an HTTP/2 upload waiting for flow control
// hears neither, and keeps the body file open.
func (c *httpConn) abort() {
	c.mu.Lock()
	sockets := c.sockets
	c.sockets = nil
	c.aborted = true
	c.mu.Unlock()
	for _, sock := range sockets {
		closeQuietly(sock)
	}
}

func (c *httpConn) newPinnedTransport(pin *PinnedTarget) *http.Transport {
	dialer := &net.Dialer{Timeout: 30 * time.Second, KeepAlive: 30 * time.Second}
	dialFn := c.transport.dialFn
	if dialFn == nil {
		dialFn = dialer.DialContext
	}
	tr := &http.Transport{
		ForceAttemptHTTP2:  true,
		DisableCompression: true,
		TLSClientConfig: &tls.Config{
			MinVersion:         tls.VersionTLS12,
			InsecureSkipVerify: c.insecureTLS, // #nosec G402 -- user-only per-request setting, flagged in events (AC-09).
			NextProtos:         []string{"h2", "http/1.1"},
		},
		DialContext: func(ctx context.Context, network, _ string) (net.Conn, error) {
			sock, err := dialFn(ctx, network, net.JoinHostPort(pin.IP.String(), pin.Port))
			if err == nil {
				c.track(sock)
			}
			return sock, err
		},
	}
	c.mu.Lock()
	c.httpTrs = append(c.httpTrs, tr)
	c.mu.Unlock()
	return tr
}
