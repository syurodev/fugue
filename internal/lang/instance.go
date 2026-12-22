package lang

import (
	"context"
	"fmt"
	"os"
	"strconv"
	"sync"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/process"
)

// instance is one server process of one root and language. Its fields guarded
// by Manager.mu are state, lastUse and stopping; cl and startErr are written
// before ready closes and read only after.
type instance struct {
	key     serverKey
	spec    *Spec
	exe     string
	rootDir string
	id      string

	ready    chan struct{}
	task     *supervise.Task
	cl       *client
	startErr error

	state    State
	lastUse  time.Time
	stopping bool

	docMu sync.Mutex
	docs  map[string]int64
}

// acquire returns the ready instance for the request's key, starting it (and
// stopping the least recently used one when four run) when none is there. The
// whole wait, startup included, ends at the deadline.
func (m *Manager) acquire(ctx context.Context, p *prepared, deadline <-chan time.Time) (*instance, error) {
	inst, err := m.getOrStart(ctx, p, deadline)
	if err != nil {
		return nil, err
	}
	select {
	case <-inst.ready:
	case <-deadline:
		return nil, errTimeout
	case <-ctx.Done():
		return nil, fmt.Errorf("lang: request canceled: %w", context.Cause(ctx))
	}
	if inst.startErr != nil {
		return nil, errcode.New(errcode.LangServerFailed, "the language server did not start")
	}
	return inst, nil
}

func (m *Manager) getOrStart(ctx context.Context, p *prepared, deadline <-chan time.Time) (*instance, error) {
	for {
		d := m.step(p)
		if d.err != nil || d.wait == nil {
			return d.inst, d.err
		}
		select {
		case <-d.wait:
		case <-deadline:
			return nil, errTimeout
		case <-ctx.Done():
			return nil, fmt.Errorf("lang: request canceled: %w", context.Cause(ctx))
		}
	}
}

// decision is one step of getOrStart: the instance to use now, or a channel to
// wait on before deciding again (a restart backoff, a stop in progress), or an
// error.
type decision struct {
	inst *instance
	wait <-chan struct{}
	err  error
}

func (m *Manager) step(p *prepared) decision {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.closed {
		return decision{err: errcode.New(errcode.Unavailable, "the host is shutting down")}
	}
	if inst := m.servers[p.key]; inst != nil {
		if inst.stopping {
			return decision{wait: inst.task.Done()}
		}
		inst.lastUse = m.clk.Now()
		return decision{inst: inst}
	}
	if gate := m.restartGateLocked(p.key); gate.err != nil || gate.wait != nil {
		return gate
	}
	if len(m.servers) >= MaxServers {
		victim := m.victimLocked()
		victim.stopping = true
		victim.task.Stop()
		return decision{wait: victim.task.Done()}
	}
	return decision{inst: m.startLocked(p)}
}

// restartGateLocked applies the restart budget: a key whose server died more
// than MaxRestarts times inside RestartWindow is failed; after a death the
// next start waits out a backoff that doubles with each death. The zero
// decision means a start may go ahead.
func (m *Manager) restartGateLocked(key serverKey) decision {
	now := m.clk.Now()
	ds := recent(m.deaths[key], now)
	if len(ds) == 0 {
		delete(m.deaths, key)
		return decision{}
	}
	m.deaths[key] = ds
	if len(ds) > MaxRestarts {
		return decision{err: errcode.New(errcode.LangServerFailed, "the language server failed too often; it is not restarted for now")}
	}
	until := ds[len(ds)-1].Add(RestartBackoff << (len(ds) - 1))
	if !until.After(now) {
		return decision{}
	}
	ch := make(chan struct{})
	timer := m.clk.NewTimer(until.Sub(now))
	m.goTask("lang.backoff", func(ctx context.Context) error {
		defer timer.Stop()
		select {
		case <-timer.C():
		case <-ctx.Done():
		}
		close(ch)
		return nil
	})
	return decision{wait: ch}
}

// victimLocked picks the server to stop for a new one: the least recently used
// that is not already stopping, else any that is (the caller waits for it).
func (m *Manager) victimLocked() *instance {
	var victim *instance
	for _, inst := range m.servers {
		switch {
		case victim == nil:
			victim = inst
		case victim.stopping && !inst.stopping:
			victim = inst
		case victim.stopping == inst.stopping && inst.lastUse.Before(victim.lastUse):
			victim = inst
		}
	}
	return victim
}

func (m *Manager) startLocked(p *prepared) *instance {
	m.seq++
	inst := &instance{
		key: p.key, spec: p.spec, exe: p.exe, rootDir: p.doc.RootDir, id: "lang-" + strconv.FormatInt(m.seq, 10),
		ready: make(chan struct{}), state: StateStarting, lastUse: m.clk.Now(), docs: map[string]int64{},
	}
	m.servers[p.key] = inst
	inst.task = m.goTask("lang.server", func(ctx context.Context) error { return m.run(ctx, inst) })
	return inst
}

// run is the life of one server: spawn and handshake, then wait for the idle
// timeout, its death or a stop request, then stop it. It removes the instance
// from the table last, so the table never undercounts running processes.
func (m *Manager) run(ctx context.Context, inst *instance) error {
	defer m.remove(inst)
	proc, reader, err := m.start(ctx, inst)
	if err != nil {
		m.log.WarnContext(ctx, "language server did not start", "server_id", inst.id, "language", inst.spec.Language, "error_kind", errKind(err))
		m.recordDeath(inst)
		inst.startErr = err
		// Failed before anyone can see it ready, so List never reports a server that did not start as starting.
		m.setState(inst, StateFailed)
		close(inst.ready)
		m.stop(ctx, inst, proc, reader)
		return nil
	}
	m.setState(inst, StateReady)
	close(inst.ready)
	m.log.InfoContext(ctx, "language server started", "server_id", inst.id, "language", inst.spec.Language)
	if m.wait(ctx, inst) == exitDied {
		m.recordDeath(inst)
	}
	m.stop(ctx, inst, proc, reader)
	return nil
}

func (m *Manager) start(ctx context.Context, inst *instance) (*process.Process, *supervise.Task, error) {
	proc, err := process.Spawn(ctx, &process.Options{
		Argv: append([]string{inst.exe}, inst.spec.Args...), Cwd: inst.rootDir, Env: m.env, Clock: m.procClk,
		Interrupt: func(c context.Context) error {
			if inst.cl == nil {
				return nil
			}
			return inst.cl.shutdown(c)
		},
		SessionID: inst.id, XDGRuntimeDir: m.xdgDir, Probe: m.probe, Logger: m.log,
		// The peer check does not consult language servers.
		StopOnly: true,
	})
	if err != nil {
		return nil, nil, fmt.Errorf("lang: spawn: %w", err)
	}
	inst.cl = newClient(proc, m.clk, m.log)
	reader := m.goTask("lang.reader", inst.cl.readLoop)
	if err := m.handshake(ctx, inst); err != nil {
		return proc, reader, err
	}
	return proc, reader, nil
}

func (m *Manager) handshake(ctx context.Context, inst *instance) error {
	timer := m.clk.NewTimer(initTimeout)
	defer timer.Stop()
	if _, err := inst.cl.call(ctx, "initialize", initializeParams(inst.rootDir, os.Getpid()), timer.C()); err != nil {
		return err
	}
	return inst.cl.notify("initialized", struct{}{})
}

type exitReason int

const (
	exitStopped exitReason = iota
	exitDied
)

// wait blocks until the server must stop: a stop request or the host context
// (exitStopped), its stdout ending (exitDied), or IdleTTL without a request.
func (m *Manager) wait(ctx context.Context, inst *instance) exitReason {
	idle := m.clk.NewTimer(IdleTTL)
	defer idle.Stop()
	for {
		select {
		case <-ctx.Done():
			return exitStopped
		case <-inst.cl.done:
			return exitDied
		case <-idle.C():
			left := m.idleLeft(inst)
			if left <= 0 {
				m.log.InfoContext(ctx, "language server idle, stopping", "server_id", inst.id)
				return exitStopped
			}
			idle.Reset(left)
		}
	}
}

func (m *Manager) idleLeft(inst *instance) time.Duration {
	m.mu.Lock()
	defer m.mu.Unlock()
	return IdleTTL - m.clk.Now().Sub(inst.lastUse)
}

// stop ends the process with the stop order (LSP shutdown and exit, then
// signals) on a context that survives the host context's cancelation, and
// waits for the read loop.
func (m *Manager) stop(ctx context.Context, inst *instance, proc *process.Process, reader *supervise.Task) {
	m.mu.Lock()
	inst.stopping = true
	m.mu.Unlock()
	if proc != nil {
		if _, err := proc.Stop(context.WithoutCancel(ctx)); err != nil {
			m.log.WarnContext(ctx, "language server stop reported an error", "server_id", inst.id, "error_kind", errKind(err))
		}
	}
	if reader != nil {
		if err := reader.Wait(); err != nil {
			m.log.WarnContext(ctx, "language server reader failed", "server_id", inst.id, "error_kind", errKind(err))
		}
	}
	m.log.InfoContext(ctx, "language server stopped", "server_id", inst.id)
}

func (m *Manager) setState(inst *instance, s State) {
	m.mu.Lock()
	inst.state = s
	m.mu.Unlock()
}

func (m *Manager) remove(inst *instance) {
	m.mu.Lock()
	if m.servers[inst.key] == inst {
		delete(m.servers, inst.key)
	}
	m.mu.Unlock()
}

func (m *Manager) recordDeath(inst *instance) {
	m.mu.Lock()
	m.deaths[inst.key] = append(recent(m.deaths[inst.key], m.clk.Now()), m.clk.Now())
	m.mu.Unlock()
}

// running returns the live instance of a key without starting one.
func (m *Manager) running(key serverKey) *instance {
	m.mu.Lock()
	defer m.mu.Unlock()
	inst := m.servers[key]
	if inst == nil || inst.stopping {
		return nil
	}
	return inst
}

// stopWorkspace stops every server of a workspace and waits for them.
func (m *Manager) stopWorkspace(workspaceID string) {
	m.stopWhere(func(k serverKey) bool { return k.workspaceID == workspaceID })
}

// Close stops every server and refuses new ones; the host calls it when it
// drains.
func (m *Manager) Close() {
	m.mu.Lock()
	m.closed = true
	m.mu.Unlock()
	m.stopWhere(func(serverKey) bool { return true })
}

func (m *Manager) stopWhere(match func(serverKey) bool) {
	m.mu.Lock()
	var tasks []*supervise.Task
	for key, inst := range m.servers {
		if match(key) {
			inst.stopping = true
			inst.task.Stop()
			tasks = append(tasks, inst.task)
		}
	}
	m.mu.Unlock()
	for _, t := range tasks {
		<-t.Done()
	}
}
