package app

import (
	"context"
	"fmt"
	"sync"
)

// taskSet counts the supervised tasks of one owner so its shutdown can wait for
// every one of them, whichever goroutine started it and whatever it returns. A
// supervise.Task is joined by whoever holds it; the tasks an owner hands out
// through a spawn func have no such holder, so the owner counts them here.
type taskSet struct {
	mu      sync.Mutex
	running int
	idle    chan struct{}
}

// start registers one task; the task calls done when it returns.
func (s *taskSet) start() {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.running == 0 {
		s.idle = make(chan struct{})
	}
	s.running++
}

func (s *taskSet) done() {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.running--
	if s.running == 0 {
		close(s.idle)
	}
}

// wait blocks until no task is running, including tasks started while it waits.
func (s *taskSet) wait(ctx context.Context) error {
	for {
		s.mu.Lock()
		if s.running == 0 {
			s.mu.Unlock()
			return nil
		}
		idle := s.idle
		s.mu.Unlock()
		select {
		case <-idle:
		case <-ctx.Done():
			return fmt.Errorf("wait for supervised tasks: %w", ctx.Err())
		}
	}
}
