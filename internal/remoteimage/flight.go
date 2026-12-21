package remoteimage

import (
	"context"
	"errors"
	"fmt"
	"sync"
)

// flight lets the callers that ask for one address at the same time share one network fetch. It starts no
// goroutine: the first caller runs the fetch and the others wait for its answer.
type flight struct {
	mu    sync.Mutex
	calls map[string]*call
}

type call struct {
	done chan struct{}
	img  *Image
	err  error
}

func (f *flight) do(ctx context.Context, key string, fetch func() (*Image, error)) (*Image, error) {
	for {
		f.mu.Lock()
		if c, ok := f.calls[key]; ok {
			f.mu.Unlock()
			select {
			case <-c.done:
			case <-ctx.Done():
				return nil, fmt.Errorf("wait for the shared fetch: %w", ctx.Err())
			}
			// The leader's own cancel is not this caller's: go round and lead the fetch instead.
			if c.err != nil && (errors.Is(c.err, context.Canceled) || errors.Is(c.err, context.DeadlineExceeded)) && ctx.Err() == nil {
				continue
			}
			return c.img, c.err
		}
		c := &call{done: make(chan struct{})}
		f.calls[key] = c
		f.mu.Unlock()
		c.img, c.err = fetch()
		f.mu.Lock()
		delete(f.calls, key)
		f.mu.Unlock()
		close(c.done)
		return c.img, c.err
	}
}
