package lang

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"sync"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/process"
)

const (
	// maxPending bounds the requests in flight to one server.
	maxPending = 32
	// maxMethodLogBytes bounds a server-chosen method name before it is logged.
	maxMethodLogBytes = 64
)

var (
	errTimeout    = errors.New("lang: request timed out")
	errServerGone = errors.New("lang: server is gone")
	errTooMany    = errors.New("lang: too many requests in flight")
)

// client speaks JSON-RPC to one running server over its stdio.
type client struct {
	proc *process.Process
	clk  clock.Clock
	log  *slog.Logger

	// done is closed when the read loop ends: the server closed stdout, sent a
	// message that broke the framing or a bound, or was stopped.
	done chan struct{}

	mu      sync.Mutex
	nextID  int64
	pending map[int64]chan *message
}

func newClient(proc *process.Process, clk clock.Clock, log *slog.Logger) *client {
	return &client{proc: proc, clk: clk, log: log, done: make(chan struct{}), pending: map[int64]chan *message{}}
}

// readLoop dispatches what the server sends until its stdout ends. Responses
// go to the request that waits for them; a server request is refused; a
// notification is dropped.
func (c *client) readLoop(ctx context.Context) error {
	defer close(c.done)
	for {
		m, err := readMessage(c.proc.Stdout())
		if err != nil {
			c.log.DebugContext(ctx, "language server stream ended", "error_kind", errKind(err))
			return nil
		}
		c.dispatch(ctx, m)
	}
}

func (c *client) dispatch(ctx context.Context, m *message) {
	switch {
	case m.Method != "" && len(m.ID) > 0:
		c.refuse(ctx, m)
	case m.Method != "":
		// A notification (logMessage, publishDiagnostics, progress): not used.
	default:
		c.deliver(m)
	}
}

func (c *client) deliver(m *message) {
	var id int64
	if json.Unmarshal(m.ID, &id) != nil {
		return
	}
	c.mu.Lock()
	ch := c.pending[id]
	delete(c.pending, id)
	c.mu.Unlock()
	if ch != nil {
		ch <- m
	}
}

// refuse answers a request the server sent to the host. The host serves none:
// workspace/applyEdit would edit files, and the rest would run commands or show
// UI. Only the method name and size are logged.
func (c *client) refuse(ctx context.Context, m *message) {
	reply := &message{ID: m.ID, Error: &rpcError{Code: codeMethodNotFound, Message: "refused"}}
	if m.Method == "workspace/applyEdit" {
		reply = &message{ID: m.ID, Result: json.RawMessage(`{"applied":false,"failureReason":"refused"}`)}
	}
	c.log.DebugContext(ctx, "language server request refused", "method", clip(m.Method), "params_bytes", len(m.Params))
	if err := c.send(reply); err != nil {
		c.log.DebugContext(ctx, "refusal not sent", "error_kind", errKind(err))
	}
}

func (c *client) send(m *message) error {
	data, err := frame(m)
	if err != nil {
		return err
	}
	if err := c.proc.WriteRaw(data); err != nil {
		return fmt.Errorf("%w: write: %w", errServerGone, err)
	}
	return nil
}

// notify sends a notification.
func (c *client) notify(method string, params any) error {
	raw, err := json.Marshal(params)
	if err != nil {
		return fmt.Errorf("lang: encode params: %w", err)
	}
	return c.send(&message{Method: method, Params: raw})
}

// call sends a request and waits for its response or the deadline, a timer of
// the injected clock. A response error code is returned as *rpcError without
// the server's text.
func (c *client) call(ctx context.Context, method string, params any, deadline <-chan time.Time) (json.RawMessage, error) {
	raw, err := json.Marshal(params)
	if err != nil {
		return nil, fmt.Errorf("lang: encode params: %w", err)
	}
	id, ch, err := c.register()
	if err != nil {
		return nil, err
	}
	defer c.unregister(id)
	idRaw, err := json.Marshal(id)
	if err != nil {
		return nil, fmt.Errorf("lang: encode id: %w", err)
	}
	if err := c.send(&message{ID: idRaw, Method: method, Params: raw}); err != nil {
		return nil, err
	}
	select {
	case m := <-ch:
		if m.Error != nil {
			return nil, &rpcError{Code: m.Error.Code}
		}
		return m.Result, nil
	case <-deadline:
		return nil, errTimeout
	case <-c.done:
		return nil, errServerGone
	case <-ctx.Done():
		return nil, fmt.Errorf("lang: request canceled: %w", context.Cause(ctx))
	}
}

func (c *client) register() (int64, chan *message, error) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if len(c.pending) >= maxPending {
		return 0, nil, errTooMany
	}
	c.nextID++
	ch := make(chan *message, 1)
	c.pending[c.nextID] = ch
	return c.nextID, ch, nil
}

func (c *client) unregister(id int64) {
	c.mu.Lock()
	delete(c.pending, id)
	c.mu.Unlock()
}

// shutdown is the protocol interrupt of the process stop order: the LSP
// shutdown request followed by the exit notification, written without waiting
// for the answer.
func (c *client) shutdown(context.Context) error {
	id, _, err := c.register()
	if err != nil {
		return err
	}
	defer c.unregister(id)
	idRaw, err := json.Marshal(id)
	if err != nil {
		return fmt.Errorf("lang: encode id: %w", err)
	}
	if err := c.send(&message{ID: idRaw, Method: "shutdown"}); err != nil {
		return err
	}
	return c.notify("exit", nil)
}

func (e *rpcError) Error() string { return fmt.Sprintf("lsp error %d", e.Code) }

// errKind names a failure for a log without quoting a server's text.
func errKind(err error) string {
	switch {
	case errors.Is(err, errMsgTooLarge):
		return "message_too_large"
	case errors.Is(err, errProtocol):
		return "protocol"
	case errors.Is(err, errTimeout):
		return "timeout"
	case errors.Is(err, errServerGone):
		return "server_gone"
	default:
		return "io"
	}
}

// clip bounds a server-chosen string before it is logged.
func clip(s string) string {
	if len(s) > maxMethodLogBytes {
		return s[:maxMethodLogBytes]
	}
	return s
}
