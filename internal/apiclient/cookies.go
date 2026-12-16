package apiclient

import (
	"net/http"
	"net/http/cookiejar"
	"sync"
)

type cookieKey struct {
	workspaceID string
	envName     string
}

// cookieStore holds in-memory cookie jars keyed by (workspace, environment).
// Cookies are never persisted to disk and are cleared on environment change,
// vault lock, and ClearCookies (api-client.mdx §5.2).
type cookieStore struct {
	mu   sync.Mutex
	jars map[cookieKey]*cookiejar.Jar
}

func newCookieStore() *cookieStore {
	return &cookieStore{jars: make(map[cookieKey]*cookiejar.Jar)}
}

func (c *cookieStore) jar(workspaceID, envName string) http.CookieJar {
	if c == nil {
		return nil
	}
	key := cookieKey{workspaceID: workspaceID, envName: envName}
	c.mu.Lock()
	defer c.mu.Unlock()
	if j, ok := c.jars[key]; ok {
		return j
	}
	j, err := cookiejar.New(nil)
	if err != nil {
		return nil
	}
	c.jars[key] = j
	return j
}

func (c *cookieStore) clear(workspaceID, envName string) {
	if c == nil {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	if envName == "" {
		for k := range c.jars {
			if k.workspaceID == workspaceID {
				delete(c.jars, k)
			}
		}
		return
	}
	delete(c.jars, cookieKey{workspaceID: workspaceID, envName: envName})
}

func (c *cookieStore) clearAll() {
	if c == nil {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	clear(c.jars)
}
