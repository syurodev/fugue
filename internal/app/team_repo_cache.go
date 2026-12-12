package app

import (
	"slices"
	"sync"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
)

const (
	// repoChoiceTTL is how long a root's repository list is reused. The card
	// refetches on every event, and the scan costs one git call per name.
	repoChoiceTTL = 30 * time.Second
	// maxRepoChoiceRoots bounds the cached roots; a host has few workspaces.
	maxRepoChoiceRoots = 16
)

// repoChoiceEntry is one root's scan: whether it needs a repository and the
// names found, valid until expires.
type repoChoiceEntry struct {
	required bool
	names    []string
	expires  time.Time
}

// repoChoiceCache holds the repository lists the proposal card offers, keyed
// by canonical root and expiring on the injected clock. It is only for the
// card's read: approve validates against the file system, never this cache.
// The zero value is ready to use.
type repoChoiceCache struct {
	mu      sync.Mutex
	entries map[string]repoChoiceEntry
}

// get returns the cached scan of root, or runs load and keeps its result. load
// reports ok=false when it could not tell, which is returned and not cached.
// Concurrent misses may each load; the last result wins, which is harmless
// for a read-only scan.
func (c *repoChoiceCache) get(clk clock.Clock, root string, load func() (required bool, names []string, ok bool)) (bool, []string, bool) {
	now := clk.Now()
	c.mu.Lock()
	entry, hit := c.entries[root]
	c.mu.Unlock()
	if hit && now.Before(entry.expires) {
		return entry.required, slices.Clone(entry.names), true
	}
	required, names, ok := load()
	if !ok {
		return false, nil, false
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.entries == nil || len(c.entries) >= maxRepoChoiceRoots {
		c.entries = make(map[string]repoChoiceEntry, maxRepoChoiceRoots)
	}
	c.entries[root] = repoChoiceEntry{required: required, names: slices.Clone(names), expires: now.Add(repoChoiceTTL)}
	return required, names, true
}
