package appwin

import (
	"context"
	"errors"
	"sync"
	"time"

	"github.com/syurodev/fugue/pkg/client"
)

// The model listing worker (FUG-125): one Host API ListVendorModels call per
// (vendor, account), off the window goroutine. A first listing can take the
// host's whole listing timeout, so every request runs in its own goroutine and
// one slow vendor never holds the others; Stop cancels them and waits.

const (
	modelsWorkerBuffer = 16
	modelsCallLimit    = 30 * time.Second
)

var (
	errModelsQueueFull = errors.New("the model listing queue is full")
	errModelsNoClient  = errors.New("the host connection is unavailable")
)

// modelsClient is the Host API surface the worker calls.
type modelsClient interface {
	ListVendorModels(ctx context.Context, vendor, accountID string, refresh bool) (client.VendorModels, error)
}

// modelsRequest names one listing. Account is empty for the default account.
type modelsRequest struct{ Vendor, Account string }

// modelsResult delivers one answer to the window goroutine. Vendor data in
// Models is untrusted: the window only draws it as text.
type modelsResult struct {
	Vendor, Account string
	Models          client.VendorModels
	Err             error
}

type modelsWorker struct {
	clientOf   func() modelsClient
	invalidate func()
	reqs       chan modelsRequest
	results    chan modelsResult
	cancel     context.CancelFunc
	done       chan struct{}
	stopOnce   sync.Once
	wg         sync.WaitGroup
}

func newModelsWorker(clientOf func() modelsClient, invalidate func()) *modelsWorker {
	return &modelsWorker{
		clientOf:   clientOf,
		invalidate: invalidate,
		reqs:       make(chan modelsRequest, modelsWorkerBuffer),
		results:    make(chan modelsResult, modelsWorkerBuffer),
		done:       make(chan struct{}),
	}
}

// Start launches the worker until Stop or ctx cancellation.
func (w *modelsWorker) Start(ctx context.Context) {
	runCtx, cancel := context.WithCancel(ctx)
	w.cancel = cancel
	go w.run(runCtx)
}

// Stop cancels the calls in flight and waits for the worker to exit.
func (w *modelsWorker) Stop() {
	w.stopOnce.Do(func() {
		if w.cancel != nil {
			w.cancel()
		}
	})
	<-w.done
}

// Do queues one listing; a full queue answers the caller with an error result
// so its in-flight mark clears.
func (w *modelsWorker) Do(req modelsRequest) {
	select {
	case w.reqs <- req:
	default:
		w.deliver(modelsResult{Vendor: req.Vendor, Account: req.Account, Err: errModelsQueueFull})
	}
}

// Results returns the channel of finished listings.
func (w *modelsWorker) Results() <-chan modelsResult { return w.results }

func (w *modelsWorker) deliver(res modelsResult) {
	select {
	case w.results <- res:
	default:
	}
	if w.invalidate != nil {
		w.invalidate()
	}
}

func (w *modelsWorker) run(ctx context.Context) {
	defer close(w.done)
	defer w.wg.Wait()
	for {
		select {
		case <-ctx.Done():
			return
		case req := <-w.reqs:
			w.wg.Add(1)
			go func() {
				defer w.wg.Done()
				w.handle(ctx, req)
			}()
		}
	}
}

func (w *modelsWorker) handle(ctx context.Context, req modelsRequest) {
	res := modelsResult{Vendor: req.Vendor, Account: req.Account}
	c := w.clientOf()
	if c == nil {
		res.Err = errModelsNoClient
		w.deliver(res)
		return
	}
	callCtx, cancel := context.WithTimeout(ctx, modelsCallLimit)
	defer cancel()
	res.Models, res.Err = c.ListVendorModels(callCtx, req.Vendor, req.Account, false)
	if ctx.Err() != nil {
		return
	}
	w.deliver(res)
}

func drainModelsResults(w *modelsWorker) []modelsResult {
	return drainChan(w.Results())
}
