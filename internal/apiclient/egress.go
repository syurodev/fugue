package apiclient

import (
	"context"
	"net"
	"net/netip"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
)

// CallerKind distinguishes user-initiated sends from agent-initiated sends.
type CallerKind string

// Supported caller kinds.
const (
	CallerUser  CallerKind = "user"
	CallerAgent CallerKind = "agent"
)

// AddressClass classifies an IP address for egress policy decisions.
type AddressClass string

// Address classes used by CheckEgressAddress (api-client.mdx §2, §3, §13).
const (
	AddrPublic    AddressClass = "public"
	AddrLoopback  AddressClass = "loopback"
	AddrLinkLocal AddressClass = "link_local"
	AddrPrivate   AddressClass = "private"
	AddrMetadata  AddressClass = "metadata"
)

func containsAnyPrefix(addr netip.Addr, prefixes []string) bool {
	for _, s := range prefixes {
		if netip.MustParsePrefix(s).Contains(addr) {
			return true
		}
	}
	return false
}

func isMetadataAddr(addr netip.Addr) bool {
	return containsAnyPrefix(addr, []string{
		"169.254.169.254/32",
		"169.254.170.2/32",
		"168.63.129.16/32",
		"192.0.0.192/32",
		"fd00:ec2::254/128",
		"100.100.100.200/32",
	})
}

func isLinkLocalAddr(addr netip.Addr) bool {
	if addr.IsLinkLocalUnicast() || addr.IsLinkLocalMulticast() || addr.IsMulticast() {
		return true
	}
	return containsAnyPrefix(addr, []string{
		"169.254.0.0/16",
		"fe80::/10",
	})
}

func isPrivateAddr(addr netip.Addr) bool {
	if addr.IsUnspecified() || addr.IsPrivate() {
		return true
	}
	return containsAnyPrefix(addr, []string{
		"10.0.0.0/8",
		"172.16.0.0/12",
		"192.168.0.0/16",
		"100.64.0.0/10",
		"192.0.0.0/24",
		"198.18.0.0/15",
		"240.0.0.0/4",
		"255.255.255.255/32",
		"0.0.0.0/8",
		"fc00::/7",
		"fec0::/10",
		"2001:db8::/32",
		"::/128",
	})
}

func isISATAPAddr(b [16]byte) bool {
	return (b[8] == 0x00 || b[8] == 0x02) && b[9] == 0x00 && b[10] == 0x5e && b[11] == 0xfe
}

// extractEmbeddedIPv4 checks IPv6 transition encodings that carry an IPv4 address:
// NAT64 (64:ff9b::/96, 64:ff9b:1::/48), 6to4 (2002::/16), IPv4-compatible (::/96),
// IPv4-translated (::ffff:0:0:0/96), and ISATAP (::5efe:a.b.c.d or ::200:5efe:a.b.c.d).
func extractEmbeddedIPv4(addr netip.Addr) (netip.Addr, bool, bool) {
	if !addr.Is6() {
		return netip.Addr{}, false, false
	}
	b := addr.As16()
	tail4 := netip.AddrFrom4([4]byte{b[12], b[13], b[14], b[15]})
	switch {
	case netip.MustParsePrefix("64:ff9b::/96").Contains(addr):
		return tail4, true, false
	case netip.MustParsePrefix("64:ff9b:1::/48").Contains(addr):
		return tail4, true, true
	case netip.MustParsePrefix("2002::/16").Contains(addr):
		return netip.AddrFrom4([4]byte{b[2], b[3], b[4], b[5]}), true, false
	case netip.MustParsePrefix("::ffff:0:0:0/96").Contains(addr),
		netip.MustParsePrefix("::/96").Contains(addr) && !addr.IsUnspecified() && !addr.IsLoopback(),
		isISATAPAddr(b):
		return tail4, true, false
	default:
		return netip.Addr{}, false, false
	}
}

// ClassifyAddr classifies addr after stripping any zone ID, unmapping
// IPv4-mapped IPv6 addresses, and inspecting embedded IPv4 transition forms.
func ClassifyAddr(addr netip.Addr) AddressClass {
	if !addr.IsValid() {
		return AddrPrivate
	}
	addr = addr.WithZone("").Unmap()
	if netip.MustParsePrefix("2001::/32").Contains(addr) {
		return AddrPrivate
	}
	if embedded, ok, forcePrivate := extractEmbeddedIPv4(addr); ok {
		cls := ClassifyAddr(embedded)
		if forcePrivate && cls == AddrPublic {
			return AddrPrivate
		}
		return cls
	}
	switch {
	case isMetadataAddr(addr):
		return AddrMetadata
	case addr.IsLoopback():
		return AddrLoopback
	case isLinkLocalAddr(addr):
		return AddrLinkLocal
	case isPrivateAddr(addr):
		return AddrPrivate
	default:
		return AddrPublic
	}
}

// EgressDecision is the result of checking one IP address for a caller.
type EgressDecision struct {
	Allowed         bool
	Class           AddressClass
	MetadataWarning bool
}

// CheckEgressAddress evaluates an IP address for caller using an explicit
// switch: unknown caller kinds fail closed (denied).
func CheckEgressAddress(caller CallerKind, addr netip.Addr) EgressDecision {
	class := ClassifyAddr(addr)
	switch caller {
	case CallerUser:
		return EgressDecision{
			Allowed:         true,
			Class:           class,
			MetadataWarning: class == AddrMetadata,
		}
	case CallerAgent:
		return EgressDecision{
			Allowed: class == AddrPublic,
			Class:   class,
		}
	default:
		return EgressDecision{
			Allowed: false,
			Class:   class,
		}
	}
}

// PinnedTarget holds the single IP checked by Egress for one connection hop.
// The dialer connects directly to IP:Port and never resolves DNS again.
type PinnedTarget struct {
	Host            string
	Port            string
	IP              netip.Addr
	Class           AddressClass
	MetadataWarning bool
	DNSMs           int64
}

// Egress resolves hosts, applies CheckEgressAddress, and pins the checked IP.
type Egress struct {
	resolver HostResolver
	clk      clock.Clock
}

// NewEgress creates an Egress checker using resolver and clk.
func NewEgress(resolver HostResolver, clk ...clock.Clock) *Egress {
	if resolver == nil {
		resolver = net.DefaultResolver
	}
	var c clock.Clock = clock.Real{}
	if len(clk) > 0 && clk[0] != nil {
		c = clk[0]
	}
	return &Egress{resolver: resolver, clk: c}
}

// ResolveAndPin resolves host via the configured HostResolver, checks every
// returned address against caller, and pins the first allowed address.
func (e *Egress) ResolveAndPin(ctx context.Context, caller CallerKind, host, port string) (*PinnedTarget, error) {
	if host == "" {
		return nil, errcode.New(errcode.APIClientInvalid, "target host is required")
	}
	if ip, err := netip.ParseAddr(host); err == nil {
		return pinSingleAddr(host, port, caller, ip)
	}
	start := e.clk.Now()
	addrs, err := e.resolver.LookupIPAddr(ctx, host)
	dnsMs := e.clk.Now().Sub(start).Milliseconds()
	if err != nil {
		return nil, errcode.New(errcode.APIClientDNSFailed, "DNS lookup failed for target host")
	}
	if len(addrs) == 0 {
		return nil, errcode.New(errcode.APIClientDNSFailed, "DNS lookup returned no addresses")
	}
	pin, selErr := selectPinnedAddr(host, port, caller, addrs)
	if selErr != nil {
		return nil, selErr
	}
	pin.DNSMs = dnsMs
	return pin, nil
}

func pinSingleAddr(host, port string, caller CallerKind, ip netip.Addr) (*PinnedTarget, error) {
	ip = ip.WithZone("").Unmap()
	dec := CheckEgressAddress(caller, ip)
	if !dec.Allowed {
		return nil, errcode.New(errcode.APIClientEgressBlocked, "target address class "+string(dec.Class)+" is blocked by egress policy")
	}
	return &PinnedTarget{
		Host:            host,
		Port:            port,
		IP:              ip,
		Class:           dec.Class,
		MetadataWarning: dec.MetadataWarning,
	}, nil
}

func selectPinnedAddr(host, port string, caller CallerKind, addrs []net.IPAddr) (*PinnedTarget, error) {
	var (
		chosen     netip.Addr
		chosenCls  AddressClass
		hasMeta    bool
		hasChecked bool
	)
	for _, a := range addrs {
		ip, ok := netip.AddrFromSlice(a.IP)
		if !ok {
			continue
		}
		ip = ip.WithZone(a.Zone).WithZone("").Unmap()
		dec := CheckEgressAddress(caller, ip)
		if !dec.Allowed {
			return nil, errcode.New(errcode.APIClientEgressBlocked, "target address class "+string(dec.Class)+" is blocked by egress policy")
		}
		if dec.MetadataWarning {
			hasMeta = true
		}
		if !hasChecked {
			chosen = ip
			chosenCls = dec.Class
			hasChecked = true
		}
	}
	if !hasChecked {
		return nil, errcode.New(errcode.APIClientDNSFailed, "DNS lookup returned no valid IP addresses")
	}
	return &PinnedTarget{
		Host:            host,
		Port:            port,
		IP:              chosen,
		Class:           chosenCls,
		MetadataWarning: hasMeta,
	}, nil
}
