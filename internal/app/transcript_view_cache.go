package app

// A bounded cache of the redacted display view of stored items, keyed by (session, item, revision). A refresh
// of the rows reads, decrypts, decodes and redacts every item of the window; with this cache only the items
// that changed since the last refresh pay that cost. An update of an item always bumps its revision, so a
// key never names two contents. Two more facts make a view stale and the cache never serves one: the
// redactor's detector changed (its generation moved), and the vault locked (the cache empties and refuses
// entries decoded before the lock). Owner: application layer.

import (
	"container/list"
	"strings"
	"sync"

	"github.com/syurodev/fugue/internal/transcript"
)

const (
	// viewCacheEntries bounds how many views the cache holds; it is above two windows of rowsWindowCap.
	viewCacheEntries = 8192
	// viewCacheBytes bounds the text the cached views hold.
	viewCacheBytes = 48 << 20
)

type viewKey struct {
	session, item string
	revision      int64
}

type viewEntry struct {
	key        viewKey
	view       TranscriptView
	generation uint64
	size       int
}

type viewCache struct {
	mu    sync.Mutex
	order *list.List // front is the most recently used
	byKey map[viewKey]*list.Element
	bytes int
	// epoch moves on every clear: a view decoded before it is never stored after it.
	epoch uint64
}

func newViewCache() *viewCache {
	return &viewCache{order: list.New(), byKey: map[viewKey]*list.Element{}}
}

// get returns the view stored for key when it was built under the redactor generation. The epoch is what a
// later put must present.
func (c *viewCache) get(key viewKey, generation uint64) (TranscriptView, uint64, bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if el, ok := c.byKey[key]; ok {
		if entry, isEntry := el.Value.(*viewEntry); isEntry && entry.generation == generation {
			c.order.MoveToFront(el)
			return entry.view, c.epoch, true
		}
		c.removeLocked(el)
	}
	return TranscriptView{}, c.epoch, false
}

// put stores view unless the cache was cleared since epoch was read.
func (c *viewCache) put(key viewKey, generation, epoch uint64, view *TranscriptView) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if epoch != c.epoch {
		return
	}
	if el, ok := c.byKey[key]; ok {
		c.removeLocked(el)
	}
	owned := cloneView(view)
	entry := &viewEntry{key: key, view: owned, generation: generation, size: viewSize(&owned)}
	c.byKey[key] = c.order.PushFront(entry)
	c.bytes += entry.size
	for c.order.Len() > viewCacheEntries || c.bytes > viewCacheBytes {
		c.removeLocked(c.order.Back())
	}
}

func (c *viewCache) removeLocked(el *list.Element) {
	if entry, ok := c.order.Remove(el).(*viewEntry); ok {
		delete(c.byKey, entry.key)
		c.bytes -= entry.size
	}
}

// clear empties the cache, for a vault lock.
func (c *viewCache) clear() {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.epoch++
	c.order.Init()
	c.byKey = map[viewKey]*list.Element{}
	c.bytes = 0
}

// dropSession forgets the views of one session, for a purge or an unregister.
func (c *viewCache) dropSession(session string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.epoch++
	for key, el := range c.byKey {
		if key.session == session {
			c.removeLocked(el)
		}
	}
}

func (c *viewCache) len() int {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.order.Len()
}

// cloneView copies every string and slice of the view, so what the cache holds is exactly what viewSize
// counts and never a window into a larger string (a diff line, the head of a long text).
func cloneView(view *TranscriptView) TranscriptView {
	out := *view
	out.Text, out.Title, out.Input, out.Link = strings.Clone(view.Text), strings.Clone(view.Title), strings.Clone(view.Input), strings.Clone(view.Link)
	if view.Files != nil {
		out.Files = make([]transcript.FileSummary, len(view.Files))
		for i, file := range view.Files {
			out.Files[i] = transcript.FileSummary{Header: strings.Clone(file.Header), Added: file.Added, Removed: file.Removed}
		}
	}
	if view.Steps != nil {
		out.Steps = make([]string, len(view.Steps))
		for i, step := range view.Steps {
			out.Steps[i] = strings.Clone(step)
		}
	}
	if view.Hook != nil {
		hook := *view.Hook
		hook.Name, hook.Event, hook.Outcome = strings.Clone(hook.Name), strings.Clone(hook.Event), strings.Clone(hook.Outcome)
		out.Hook = &hook
	}
	if view.ExitCode != nil {
		code := *view.ExitCode
		out.ExitCode = &code
	}
	return out
}

// viewSize is the bytes a cloned view retains: its fixed part plus the real length of every string.
func viewSize(view *TranscriptView) int {
	const header, perFile, perStep = 192, 48, 16
	size := header + len(view.Text) + len(view.Title) + len(view.Input) + len(view.Link)
	for i := range view.Files {
		size += perFile + len(view.Files[i].Header)
	}
	for _, step := range view.Steps {
		size += perStep + len(step)
	}
	if view.Hook != nil {
		size += 64 + len(view.Hook.Name) + len(view.Hook.Event) + len(view.Hook.Outcome)
	}
	return size
}
