package apiclient

import (
	"crypto/sha256"
	"encoding/hex"
	"slices"
	"sync"
	"time"
)

const (
	// WarningTokenTTL is how long a user warning confirmation token stays valid.
	WarningTokenTTL = 2 * time.Minute
	// maxWarningTokens bounds pending warning confirmation tokens in memory.
	maxWarningTokens  = 64
	warningTokenBytes = 32
)

type warningTokenEntry struct {
	owner       string
	workspaceID string
	digest      [sha256.Size]byte
	expires     time.Time
}

type warningTokens struct {
	mu sync.Mutex
	m  map[[sha256.Size]byte]warningTokenEntry
}

func newWarningTokens() *warningTokens {
	return &warningTokens{m: make(map[[sha256.Size]byte]warningTokenEntry)}
}

func warningDigest(method, displayURL, envName, envLabel string, warnings []WarningItem) [sha256.Size]byte {
	codes := make([]string, len(warnings))
	for i, w := range warnings {
		codes[i] = w.Code
	}
	slices.Sort(codes)
	h := sha256.New()
	writePart := func(s string) {
		h.Write([]byte(s))
		h.Write([]byte{0})
	}
	writePart(method)
	writePart(displayURL)
	writePart(envName)
	writePart(envLabel)
	for _, c := range codes {
		writePart(c)
	}
	var sum [sha256.Size]byte
	h.Sum(sum[:0])
	return sum
}

func (w *warningTokens) issue(owner, workspaceID string, digest [sha256.Size]byte, raw []byte, now time.Time) string {
	token := hex.EncodeToString(raw)
	key := sha256.Sum256([]byte(token))
	w.mu.Lock()
	defer w.mu.Unlock()
	for k, old := range w.m {
		if !now.Before(old.expires) {
			delete(w.m, k)
		}
	}
	if len(w.m) >= maxWarningTokens {
		// Evict the entry closest to expiry so the warning UI can still proceed.
		var (
			oldestKey [sha256.Size]byte
			earliest  time.Time
			hasOldest bool
		)
		for k, entry := range w.m {
			if !hasOldest || entry.expires.Before(earliest) {
				oldestKey = k
				earliest = entry.expires
				hasOldest = true
			}
		}
		if hasOldest {
			delete(w.m, oldestKey)
		}
	}
	w.m[key] = warningTokenEntry{
		owner:       owner,
		workspaceID: workspaceID,
		digest:      digest,
		expires:     now.Add(WarningTokenTTL),
	}
	return token
}

func (w *warningTokens) spend(token, owner, workspaceID string, digest [sha256.Size]byte, now time.Time) bool {
	if token == "" {
		return false
	}
	key := sha256.Sum256([]byte(token))
	w.mu.Lock()
	defer w.mu.Unlock()
	entry, ok := w.m[key]
	if !ok {
		return false
	}
	if !now.Before(entry.expires) {
		delete(w.m, key)
		return false
	}
	if !sameTextConst(entry.owner, owner) || !sameTextConst(entry.workspaceID, workspaceID) || entry.digest != digest {
		return false
	}
	delete(w.m, key)
	return true
}

func (w *warningTokens) clear() {
	w.mu.Lock()
	defer w.mu.Unlock()
	clear(w.m)
}
