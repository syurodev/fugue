package database

import "sync"

// catalogKey names one cache entry: a connection, a database and a schema. The
// entry of the schema list has an empty schema.
type catalogKey struct {
	conn, database, schema string
}

// catalogEntry is what is known of one key. Everything in it is immutable once
// stored, so readers may share it.
type catalogEntry struct {
	// gen is the generation of the pool that read it: a new pool (a saved
	// connection, a vault lock, an idle close) means a stale entry.
	gen     uint64
	schemas *SchemaList
	objects *ObjectList
	columns *columnSet
	tables  map[string]*TableDescription
}

// columnSet is the bulk columns read of one schema, for the completion snapshot.
type columnSet struct {
	refs     []ColumnRef
	warnings []Warning
}

// catalogCache keeps catalog reads per connection, database and schema
// (database.mdx §8). It is bounded: it holds at most maxCatalogCacheEntries
// entries and maxCachedTables described tables per entry.
type catalogCache struct {
	mu      sync.Mutex
	entries map[catalogKey]*catalogEntry
	// epochs counts invalidations per connection. A read that started before an
	// invalidation must not store its (stale) result after it.
	epochs map[string]uint64
	// global is bumped when every connection's counter is reset.
	global uint64
}

// cacheEpoch is the invalidation state a read saw before it queried.
type cacheEpoch struct{ global, conn uint64 }

func newCatalogCache() *catalogCache {
	return &catalogCache{entries: make(map[catalogKey]*catalogEntry), epochs: make(map[string]uint64)}
}

// epoch returns the invalidation count of a connection; a read takes it before
// it queries and passes it back when it stores.
func (c *catalogCache) epoch(conn string) cacheEpoch {
	c.mu.Lock()
	defer c.mu.Unlock()
	return cacheEpoch{c.global, c.epochs[conn]}
}

// read calls fn with the live entry of key, if any, under the lock. An entry of
// another pool generation is dropped.
func (c *catalogCache) read(k catalogKey, gen uint64, fn func(*catalogEntry)) {
	c.mu.Lock()
	defer c.mu.Unlock()
	e, ok := c.entries[k]
	if ok && e.gen != gen {
		delete(c.entries, k)
		return
	}
	if ok {
		fn(e)
	}
}

// store calls fn with the entry of key, creating it, unless the connection was
// invalidated since epoch was taken.
func (c *catalogCache) store(k catalogKey, gen uint64, epoch cacheEpoch, fn func(*catalogEntry)) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if (cacheEpoch{c.global, c.epochs[k.conn]}) != epoch {
		return
	}
	e, ok := c.entries[k]
	if ok && e.gen != gen {
		ok = false
	}
	if !ok {
		if len(c.entries) >= maxCatalogCacheEntries {
			c.entries = make(map[catalogKey]*catalogEntry)
		}
		e = &catalogEntry{gen: gen, tables: make(map[string]*TableDescription)}
		c.entries[k] = e
	}
	fn(e)
}

// invalidate drops what is cached for a connection. With a schema it drops that
// schema's entry and the schema list of the database; with none, every entry of
// the database; with all, every entry of the connection. It bumps the epoch, so
// reads in flight do not store.
func (c *catalogCache) invalidate(conn, database, schema string, all bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.epochs[conn]++
	if len(c.epochs) > maxCatalogCacheEntries*4 {
		// A connection that is gone leaves its counter; bound the map.
		c.global++
		c.epochs = map[string]uint64{conn: 1}
	}
	for k := range c.entries {
		switch {
		case k.conn != conn:
		case all, k.database == database && (schema == "" || k.schema == "" || k.schema == schema):
			delete(c.entries, k)
		}
	}
}

// clear drops everything, for a vault lock.
func (c *catalogCache) clear() {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.entries = make(map[catalogKey]*catalogEntry)
	c.epochs = make(map[string]uint64)
	c.global++
}
