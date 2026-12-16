package apiclient

import (
	"context"
	"net"
	"net/netip"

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
		"fc00::/7",
		"0.0.0.0/8",
		"::/128",
	})
}

// ClassifyAddr classifies addr after unmapping IPv4-mapped IPv6 addresses.
func ClassifyAddr(addr netip.Addr) AddressClass {
	if !addr.IsValid() {
		return AddrPrivate
	}
	addr = addr.Unmap()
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

// CheckEgressAddress evaluates an IP address for caller:
//   - CallerUser: always allowed; MetadataWarning is true for cloud metadata IPs.
//   - CallerAgent: only AddrPublic is allowed; loopback, link-local, private
//     and metadata addresses are denied (S2a adds origin matching on top).
func CheckEgressAddress(caller CallerKind, addr netip.Addr) EgressDecision {
	class := ClassifyAddr(addr)
	if caller == CallerAgent {
		return EgressDecision{
			Allowed: class == AddrPublic,
			Class:   class,
		}
	}
	return EgressDecision{
		Allowed:         true,
		Class:           class,
		MetadataWarning: class == AddrMetadata,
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
}

// Egress resolves hosts, applies CheckEgressAddress, and pins the checked IP.
type Egress struct {
	resolver HostResolver
}

// NewEgress creates an Egress checker using resolver (or net.DefaultResolver
// when nil).
func NewEgress(resolver HostResolver) *Egress {
	if resolver == nil {
		resolver = net.DefaultResolver
	}
	return &Egress{resolver: resolver}
}

// ResolveAndPin resolves host via the configured HostResolver, checks every
// returned address against caller, and pins the first allowed address.
// For CallerAgent, if any returned address is in a denied range the lookup is
// refused. For CallerUser, MetadataWarning is set if any returned address is a
// cloud metadata address.
func (e *Egress) ResolveAndPin(ctx context.Context, caller CallerKind, host, port string) (*PinnedTarget, error) {
	if host == "" {
		return nil, errcode.New(errcode.APIClientInvalid, "target host is required")
	}
	if ip, err := netip.ParseAddr(host); err == nil {
		return pinSingleAddr(host, port, caller, ip)
	}
	addrs, err := e.resolver.LookupIPAddr(ctx, host)
	if err != nil {
		return nil, errcode.New(errcode.APIClientDNSFailed, "DNS lookup failed for target host")
	}
	if len(addrs) == 0 {
		return nil, errcode.New(errcode.APIClientDNSFailed, "DNS lookup returned no addresses")
	}
	return selectPinnedAddr(host, port, caller, addrs)
}

func pinSingleAddr(host, port string, caller CallerKind, ip netip.Addr) (*PinnedTarget, error) {
	ip = ip.Unmap()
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
		ip = ip.Unmap()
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
