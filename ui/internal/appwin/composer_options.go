package appwin

import (
	"strconv"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/session"
	"github.com/syurodev/fugue/ui/internal/workspace"
)

const (
	newSessionLabel     = "New session"
	labelVendorDefault  = "vendor default"
	readOnlyChipTooltip = "Fixed for this session — start a new session to change it"
)

// effortLevel is one segment of the effort row: id is the value the host's
// profile allowlist accepts (empty uses the vendor's default), label what the
// segment says.
type effortLevel struct{ id, label string }

func effortLevels() []effortLevel {
	return []effortLevel{
		{"", "Auto"},
		{"low", "low"},
		{"medium", "med"},
		{"high", "high"},
		{"xhigh", "xhigh"},
		{"max", "max"},
	}
}

func effortSegments() []kit.SegmentedOption {
	levels := effortLevels()
	opts := make([]kit.SegmentedOption, 0, len(levels))
	for _, l := range levels {
		opts = append(opts, kit.SegmentedOption{ID: l.id, Label: l.label})
	}
	return opts
}

// effortIndex is the segment of effort, Auto for an unknown value.
func effortIndex(effort string) int {
	for i, l := range effortLevels() {
		if l.id == effort {
			return i
		}
	}
	return 0
}

// capacityMessage words a vendor.capacity refusal from the host's typed
// counts.
func capacityMessage(c client.Capacity) string {
	if c.Limit <= 0 {
		return "The host is at its vendor session limit. Close a session, or raise max_sessions in the host config."
	}
	counts := strconv.Itoa(c.Running) + " of " + strconv.Itoa(c.Limit)
	if c.Scope == client.CapacityScopeAccount {
		return counts + " sessions are running on this vendor account. Close a session, or raise per_account_sessions in the host config."
	}
	return counts + " vendor sessions are running. Close a session, or raise max_sessions in the host config."
}

func knownVendors() []string {
	return []string{client.VendorClaude, client.VendorCodex, client.VendorAGY}
}

func vendorDisplayName(vendor string) string {
	switch vendor {
	case client.VendorClaude:
		return "Claude"
	case client.VendorCodex:
		return "Codex"
	case client.VendorAGY:
		return "Antigravity"
	default:
		if vendor == "" {
			return "Claude"
		}
		return vendor
	}
}

func vendorIcon(vendor string) kit.IconName {
	switch vendor {
	case client.VendorClaude, "":
		return kit.IconVendorClaude
	case client.VendorCodex:
		return kit.IconVendorCodex
	case client.VendorAGY:
		return kit.IconVendorAGY
	default:
		return kit.IconCPU
	}
}

func usableWorkspaceRoots(sc *screens, wsID string) []workspace.Root {
	if wsID == "" {
		return nil
	}
	det, ok := sc.workspaces.DetailFor(wsID)
	if !ok {
		return nil
	}
	var roots []workspace.Root
	for _, r := range det.Roots {
		if !r.Missing {
			roots = append(roots, r)
		}
	}
	return roots
}

func sessionSortTime(s *session.Session) string {
	if s.UpdatedAt != "" {
		return s.UpdatedAt
	}
	return s.CreatedAt
}

// prune drops the state of sessions that left the list.
func (c *composer) prune(known map[string]bool) {
	for id := range c.states {
		if !known[id] {
			delete(c.states, id)
		}
	}
	for id := range c.sessionChips {
		if !known[id] {
			delete(c.sessionChips, id)
		}
	}
}

// applyProbes replaces the probed capabilities.
func (c *composer) applyProbes(probes []client.VendorProbe) {
	c.applyProbeResult(probes, nil)
}

func (c *composer) applyProbeResult(probes []client.VendorProbe, err error) {
	c.probeFailed = err != nil
	for i := range probes {
		p := &probes[i]
		c.probes[p.Vendor] = *p
		c.caps[p.Vendor] = p.Capability
	}
}

// knowsVendor reports a probed answer for the vendor.
func (c *composer) knowsVendor(vendor string) bool {
	_, ok := c.caps[vendor]
	return ok
}

// steerOK reports whether the vendor accepts input mid-turn (§6).
func (c *composer) steerOK(vendor string) bool { return c.caps[vendor].Steer }

// interruptOK reports whether the vendor stops a running turn (§6).
func (c *composer) interruptOK(vendor string) bool { return c.caps[vendor].Interrupt }
