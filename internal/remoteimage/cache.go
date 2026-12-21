package remoteimage

import (
	"container/list"
	"sync"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
)

// The sizes. The cache holds what a long transcript scrolls through again and again: 64 images or 32 MiB,
// whichever is reached first, each for 10 minutes. The rate limit allows 60 network fetches per session per
// minute; a cache hit costs none.
const (
	cacheMaxBytes   = 32 << 20
	cacheMaxEntries = 64
	cacheTTL        = 10 * time.Minute
	// A failed address is remembered for a minute, up to 128 of them.
	failureTTL     = time.Minute
	failureMaxKeep = 128

	rateWindow     = time.Minute
	rateMax        = 60
	rateMaxTracked = 256
)

type cacheEntry struct {
	url     string
	img     *Image
	expires time.Time
}

// cache is a least-recently-used cache bounded by bytes and entries.
type cache struct {
	clock clock.Clock
	mu    sync.Mutex
	order *list.List
	byURL map[string]*list.Element
	bytes int
	fails map[string]failure
}

type failure struct {
	err     error
	expires time.Time
}

func newCache(clk clock.Clock) *cache {
	return &cache{clock: clk, order: list.New(), byURL: map[string]*list.Element{}, fails: map[string]failure{}}
}

func (c *cache) get(url string) (*Image, bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	el, ok := c.byURL[url]
	if !ok {
		return nil, false
	}
	entry := entryOf(el)
	if entry == nil || !c.clock.Now().Before(entry.expires) {
		c.remove(el)
		return nil, false
	}
	c.order.MoveToFront(el)
	return entry.img, true
}

func (c *cache) put(url string, img *Image) {
	if len(img.Data) > cacheMaxBytes {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	if el, ok := c.byURL[url]; ok {
		c.remove(el)
	}
	c.byURL[url] = c.order.PushFront(&cacheEntry{url: url, img: img, expires: c.clock.Now().Add(cacheTTL)})
	c.bytes += len(img.Data)
	for c.bytes > cacheMaxBytes || c.order.Len() > cacheMaxEntries {
		c.remove(c.order.Back())
	}
}

func (c *cache) remove(el *list.Element) {
	c.order.Remove(el)
	if entry := entryOf(el); entry != nil {
		delete(c.byURL, entry.url)
		c.bytes -= len(entry.img.Data)
	}
}

// entryOf reads an element of the list; only *cacheEntry is ever stored.
func entryOf(el *list.Element) *cacheEntry {
	entry, ok := el.Value.(*cacheEntry)
	if !ok {
		return nil
	}
	return entry
}

type window struct {
	start time.Time
	count int
}

// limiter is a fixed-window counter per session.
type limiter struct {
	clock    clock.Clock
	mu       sync.Mutex
	sessions map[string]*window
}

func newLimiter(clk clock.Clock) *limiter {
	return &limiter{clock: clk, sessions: map[string]*window{}}
}

func (l *limiter) allow(session string) bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	now := l.clock.Now()
	if len(l.sessions) >= rateMaxTracked {
		for id, w := range l.sessions {
			if now.Sub(w.start) >= rateWindow {
				delete(l.sessions, id)
			}
		}
	}
	w := l.sessions[session]
	if w == nil || now.Sub(w.start) >= rateWindow {
		w = &window{start: now}
		l.sessions[session] = w
	}
	if w.count >= rateMax {
		return false
	}
	w.count++
	return true
}

// failure returns the remembered failure of an address, if it is still fresh.
func (c *cache) failure(url string) (cached error, found bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	f, ok := c.fails[url]
	if !ok || !c.clock.Now().Before(f.expires) {
		delete(c.fails, url)
		return nil, false
	}
	return f.err, true
}

func (c *cache) putFailure(url string, err error) {
	c.mu.Lock()
	defer c.mu.Unlock()
	now := c.clock.Now()
	if len(c.fails) >= failureMaxKeep {
		for key, f := range c.fails {
			if !now.Before(f.expires) {
				delete(c.fails, key)
			}
		}
		if len(c.fails) >= failureMaxKeep {
			return
		}
	}
	c.fails[url] = failure{err: err, expires: now.Add(failureTTL)}
}
