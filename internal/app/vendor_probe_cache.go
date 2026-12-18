package app

import (
	"sync"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
)

// VendorProbeTTL is how long one successful probe answers later reads. The
// composer reads the probes on every menu open and every attachment check, and
// each real probe runs the vendor's CLI, so a short cache keeps those reads
// cheap. A probe that does not succeed is never cached.
const VendorProbeTTL = 60 * time.Second

type probeEntry struct {
	check vendorCheck
	at    time.Time
}

// probeCache holds the last successful check of each vendor. A nil cache (a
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

// get returns the cached check while it is younger than VendorProbeTTL.
func (c *probeCache) get(name string) (vendorCheck, bool) {
	if c == nil {
		return vendorCheck{}, false
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	e, ok := c.entries[name]
	if !ok || c.clock.Now().Sub(e.at) >= VendorProbeTTL {
		return vendorCheck{}, false
	}
	return e.check, true
}

// put records a successful check.
func (c *probeCache) put(name string, check *vendorCheck) {
	if c == nil {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	c.entries[name] = probeEntry{check: *check, at: c.clock.Now()}
}

// drop forgets a vendor: its login or CLI changed, or a check failed.
func (c *probeCache) drop(name string) {
	if c == nil {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	delete(c.entries, name)
}
