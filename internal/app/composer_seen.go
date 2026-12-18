package app

import (
	"slices"
	"sync"

	"github.com/syurodev/fugue/internal/vendor"
)

// seenCommandLimit bounds the remembered draft lists: one per vendor,
// workspace and root.
const seenCommandLimit = 64

type seenEntry struct {
	list     []vendor.SlashCommand
	revision uint64
}

// seenCommands remembers, in memory only, the newest command list each
// (vendor, workspace, root) reported, so a draft pane can show it before any
// session of its own exists. The session actor records a list when the vendor
// reports a changed one. The least recently used entry goes first. The zero
// value is ready.
type seenCommands struct {
	mu      sync.Mutex
	entries map[string]seenEntry
	// order lists the keys from least to most recently used.
	order   []string
	counter uint64
}

func seenKey(vendorName, workspaceID, rootName string) string {
	return vendorName + "\x00" + workspaceID + "\x00" + rootName
}

func (c *seenCommands) touchLocked(key string) {
	if i := slices.Index(c.order, key); i >= 0 {
		c.order = slices.Delete(c.order, i, i+1)
	}
	c.order = append(c.order, key)
}

// put records a list and returns its seen revision, a counter that only rises.
func (c *seenCommands) put(key string, list []vendor.SlashCommand) uint64 {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.entries == nil {
		c.entries = map[string]seenEntry{}
	}
	if _, ok := c.entries[key]; !ok && len(c.entries) >= seenCommandLimit {
		delete(c.entries, c.order[0])
		c.order = c.order[1:]
	}
	c.counter++
	c.entries[key] = seenEntry{list: slices.Clone(list), revision: c.counter}
	c.touchLocked(key)
	return c.counter
}

func (c *seenCommands) get(key string) (list []vendor.SlashCommand, revision uint64, ok bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	e, ok := c.entries[key]
	if !ok {
		return nil, 0, false
	}
	c.touchLocked(key)
	return e.list, e.revision, true
}

// rememberCommands records the list a draft pane of this vendor, workspace and
// root shows before it has a session. The session's own list is the one the
// menu shows, with the terminal commands already hidden; the vendor's raw list
// stands in when the session does not publish one.
func (a *vendorSessionActor) rememberCommands(raw []vendor.SlashCommand) {
	list := raw
	if p, ok := a.session.(interface{ SlashCommands() []vendor.SlashCommand }); ok {
		list = p.SlashCommands()
	}
	a.manager.seen.put(seenKey(a.info.Vendor, a.info.WorkspaceID, a.info.WorkspaceRoot), list)
}
