package database

import "sync"

// MaxServiceRetainedBytes bounds what all sessions together keep of cut cells
// for FetchCell (the per-session limit is MaxRetainedBytes). The server is
// untrusted: a few sessions must not be able to fill the host's memory.
const MaxServiceRetainedBytes = 256 << 20

// byteBudget is a shared byte counter with a limit.
type byteBudget struct {
	mu          sync.Mutex
	used, limit int64
}

// reserve takes n bytes, or reports false when they would pass the limit.
func (b *byteBudget) reserve(n int) bool {
	b.mu.Lock()
	defer b.mu.Unlock()
	if b.used+int64(n) > b.limit {
		return false
	}
	b.used += int64(n)
	return true
}

func (b *byteBudget) release(n int) {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.used = max(b.used-int64(n), 0)
}

func (b *byteBudget) inUse() int64 {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.used
}
