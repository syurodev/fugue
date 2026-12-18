package app

import (
	"sync"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
)

// VendorProbeTTL is how long one successful probe answers later reads. The
// composer reads the probes on every menu open and every attachment check, and
// each real probe runs the vendor's CLI, so a short cache keeps those reads
// cheap.
const VendorProbeTTL = 60 * time.Second

// VendorProbeFailureTTL is how long a probe that did not succeed (a missing
// CLI, a failure or a stall) answers later reads. It is short so a fixed state
// shows soon, and long enough that a hung CLI does not make every draft read
// wait out the whole limit again. ProbeFresh, CheckAccounts and Refresh run the
// probe regardless, and a successful probe replaces the entry at once.
const VendorProbeFailureTTL = 15 * time.Second

type probeEntry struct {
	check vendorCheck
	at    time.Time
}

// probeCache holds the last check of each vendor. A nil cache (a
// direct test literal) caches nothing.
type probeCache struct {
	clock   clock.Clock
	mu      sync.Mutex
	entries map[string]probeEntry
}

func newProbeCache(clk clock.Clock) *probeCache {
	if clk == nil {
		clk = clock.Real{}
	}
	return &probeCache{clock: clk, entries: map[string]probeEntry{}}
}

// get returns the cached check while it is younger than its TTL: VendorProbeTTL
// for a successful check, VendorProbeFailureTTL for any other.
func (c *probeCache) get(name string) (vendorCheck, bool) {
	if c == nil {
		return vendorCheck{}, false
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	e, ok := c.entries[name]
	ttl := VendorProbeTTL
	if e.check.Outcome != CheckOK {
		ttl = VendorProbeFailureTTL
	}
	if !ok || c.clock.Now().Sub(e.at) >= ttl {
		return vendorCheck{}, false
	}
	return e.check, true
}

// put records a check; a later one replaces it, so an OK result ends a cached
// failure at once.
func (c *probeCache) put(name string, check *vendorCheck) {
	if c == nil {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	c.entries[name] = probeEntry{check: *check, at: c.clock.Now()}
}
