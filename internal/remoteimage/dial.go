package remoteimage

import (
	"context"
	"errors"
	"fmt"
	"net"
	"net/netip"
	"syscall"
	"time"
)

const dialTimeout = 5 * time.Second

var errNoAddress = errors.New("remoteimage: the host has no address")

// dial resolves the host itself and dials each address with a Control hook, which runs on the final address
// of the socket just before it connects. The check therefore sees what is really connected to, whatever DNS
// said first (a rebinding answer, an IPv4-mapped IPv6 address), and applies to every redirect hop alike
// because each hop dials through here.
func (f *Fetcher) dial(ctx context.Context, network, address string) (net.Conn, error) {
	host, port, err := net.SplitHostPort(address)
	if err != nil {
		return nil, fmt.Errorf("split the dial address: %w", err)
	}
	addrs, err := f.resolve(ctx, host)
	if err != nil {
		return nil, err
	}
	dialer := net.Dialer{Timeout: dialTimeout, Control: f.control}
	last := errBlockedAddress
	for _, addr := range addrs {
		conn, dialErr := dialer.DialContext(ctx, network, net.JoinHostPort(addr.String(), port))
		if dialErr == nil {
			return conn, nil
		}
		last = dialErr
		if ctx.Err() != nil {
			break
		}
	}
	return nil, last
}

func (f *Fetcher) resolve(ctx context.Context, host string) ([]netip.Addr, error) {
	if addr, err := netip.ParseAddr(host); err == nil {
		return []netip.Addr{addr}, nil
	}
	addrs, err := f.opts.Resolver.LookupNetIP(ctx, "ip", host)
	if err != nil {
		return nil, fmt.Errorf("resolve the image host: %w", err)
	}
	if len(addrs) == 0 {
		return nil, fmt.Errorf("resolve the image host: %w", errNoAddress)
	}
	return addrs, nil
}

// control refuses a socket whose final address the policy does not allow.
func (f *Fetcher) control(_, address string, _ syscall.RawConn) error {
	ap, err := netip.ParseAddrPort(address)
	if err != nil || !f.opts.AllowAddr(ap.Addr()) {
		return errBlockedAddress
	}
	return nil
}
