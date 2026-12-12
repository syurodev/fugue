package sshconn

import (
	"context"
	"net"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// Network resolves names and dials. It is a port so a test can fail one step
// without a real network.
type Network interface {
	LookupHost(ctx context.Context, host string) ([]string, error)
	DialContext(ctx context.Context, network, addr string) (net.Conn, error)
}

type osNetwork struct{}

func (osNetwork) LookupHost(ctx context.Context, host string) ([]string, error) {
	addrs, err := net.DefaultResolver.LookupHost(ctx, host)
	if err != nil {
		return nil, errcode.Wrap(errcode.Unavailable, "resolve host", err)
	}
	return addrs, nil
}

func (osNetwork) DialContext(ctx context.Context, network, addr string) (net.Conn, error) {
	var d net.Dialer
	c, err := d.DialContext(ctx, network, addr)
	if err != nil {
		return nil, errcode.Wrap(errcode.Unavailable, "dial", err)
	}
	return c, nil
}
