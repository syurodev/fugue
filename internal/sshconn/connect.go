package sshconn

import (
	"context"
	"errors"
	"io"
	"net"
	"net/netip"
	"strconv"
	"strings"
	"sync"

	"golang.org/x/crypto/ssh"
	"golang.org/x/crypto/ssh/agent"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// Warning codes. A warning never fails an attempt; Test reports them and the
// host logs the code only.
const (
	WarningKeyFileMode = "key_file_mode_wider_than_0600"
	WarningSHA1HostKey = "host_key_algorithm_sha1_only"
)

// StepStatus is where a step stands.
type StepStatus string

// The statuses of a StepEvent.
const (
	StepRunning StepStatus = "running"
	StepOK      StepStatus = "ok"
	StepFailed  StepStatus = "failed"
)

// StepEvent is one progress report of a connection attempt. For a failed host
// key step it carries the fingerprints; it never carries a host, a path or
// text the server sent.
type StepEvent struct {
	Step        Step
	Hop         Hop
	Status      StepStatus
	Code        errcode.Code
	Fingerprint string
	Known       []string
}

// chain is an established client and what must close with it.
type chain struct {
	client  *ssh.Client
	closers []io.Closer
	// ids are the configurations the client depends on besides its own: the
	// jump.
	ids []string
}

func (c *chain) close() {
	closeQuietly(c.client)
	for i := len(c.closers) - 1; i >= 0; i-- {
		closeQuietly(c.closers[i])
	}
}

// attempt is one connection attempt to a configuration, through its jump when
// it has one.
type attempt struct {
	s *Service
	// emit receives the progress, one event at a time; nil discards it.
	emit func(StepEvent)
	// kept holds the NEVER secrets of this attempt's client by configuration
	// id, so one automatic reconnect does not ask again. The owner zeroes it.
	kept map[string][]byte

	// noteJump, when set, is told the jump id before any dialing.
	noteJump func(id string)
	emitMu   sync.Mutex
	mu       sync.Mutex
	warnings []string
}

// send reports one event. Steps come from the caller's goroutine and from the
// library's key exchange goroutine, so reports are serialized.
func (a *attempt) send(ev *StepEvent) {
	if a.emit == nil {
		return
	}
	a.emitMu.Lock()
	defer a.emitMu.Unlock()
	a.emit(*ev)
}

func (a *attempt) step(step Step, hop Hop, st StepStatus) {
	a.send(&StepEvent{Step: step, Hop: hop, Status: st})
}

func (a *attempt) fail(e *ConnectError) *ConnectError {
	a.send(&StepEvent{Step: e.Step, Hop: e.Hop, Status: StepFailed, Code: errcode.CodeOf(e), Fingerprint: e.Fingerprint, Known: e.Known})
	return e
}

func (a *attempt) warn(code string) {
	a.mu.Lock()
	defer a.mu.Unlock()
	for _, w := range a.warnings {
		if w == code {
			return
		}
	}
	a.warnings = append(a.warnings, code)
	a.s.log.Warn("ssh connection warning", "warning", code)
}

func (a *attempt) warned() []string {
	a.mu.Lock()
	defer a.mu.Unlock()
	return append([]string(nil), a.warnings...)
}

func (s *Service) loadConn(ctx context.Context, id string) (Config, body, error) {
	if _, err := s.requireUnlocked(); err != nil {
		return Config{}, body{}, err
	}
	r, err := loadRow(ctx, s.db, id)
	if err != nil {
		return Config{}, body{}, err
	}
	return s.open(&r)
}

// connect builds the chain of clients for configuration id: its jump first
// when it has one (SSH-06 allows one level), then the target through it.
func (a *attempt) connect(ctx context.Context, id string) (*chain, error) {
	c, b, err := a.s.loadConn(ctx, id)
	if err != nil {
		return nil, err
	}
	if c.ProxyJumpID == "" {
		client, hopErr := a.hop(ctx, &c, &b, HopTarget, a.dialTCP(&c, HopTarget))
		if hopErr != nil {
			return nil, hopErr
		}
		return &chain{client: client}, nil
	}
	if a.noteJump != nil {
		a.noteJump(c.ProxyJumpID)
	}
	jc, jb, err := a.s.loadConn(ctx, c.ProxyJumpID)
	if err != nil {
		return nil, err
	}
	if jc.ProxyJumpID != "" {
		return nil, errcode.New(errcode.SSHInvalidConfig, "the jump configuration has its own jump; only one level is allowed")
	}
	jump, err := a.hop(ctx, &jc, &jb, HopJump, a.dialTCP(&jc, HopJump))
	if err != nil {
		return nil, err
	}
	target := net.JoinHostPort(c.Host, strconv.Itoa(c.Port))
	client, err := a.hop(ctx, &c, &b, HopTarget, a.dialVia(jump, target))
	if err != nil {
		closeQuietly(jump)
		return nil, err
	}
	return &chain{client: client, closers: []io.Closer{jump}, ids: []string{jc.ID}}, nil
}

// dialVia opens the target through the bastion's direct-tcpip channel.
func (a *attempt) dialVia(jump *ssh.Client, target string) func(context.Context) (net.Conn, error) {
	return func(ctx context.Context) (net.Conn, error) {
		a.step(StepJump, HopTarget, StepRunning)
		conn, timedOut, err := a.s.dialChannel(ctx, jump, target, nil)
		if err != nil {
			return nil, a.fail(failure(ctx, StepJump, HopTarget, errcode.SSHConnectFailed, timedOut))
		}
		a.step(StepJump, HopTarget, StepOK)
		return conn, nil
	}
}

// failure builds the error of a step that failed for a reason the server or
// network chose: a deadline, a cancellation or a plain failure. The text is
// fixed, never the cause's.
func failure(ctx context.Context, step Step, hop Hop, code errcode.Code, timedOut bool) *ConnectError {
	switch {
	case timedOut:
		return connectErr(step, hop, errcode.DeadlineExceeded, "the step timed out")
	case ctx.Err() != nil:
		return connectErr(step, hop, errcode.Canceled, "the connection was canceled")
	default:
		return connectErr(step, hop, code, "the step failed")
	}
}

// dialTCP resolves the host and connects to it, each within DialTimeout in
// all (ssh.mdx §4).
func (a *attempt) dialTCP(c *Config, hop Hop) func(context.Context) (net.Conn, error) {
	return func(ctx context.Context) (net.Conn, error) {
		pctx, ph := a.s.startPhase(ctx)
		conn, err := a.dialTCPIn(pctx, ph, c, hop)
		ph.end()
		if err != nil {
			return nil, err
		}
		return conn, nil
	}
}

func (a *attempt) dialTCPIn(ctx context.Context, ph *phase, c *Config, hop Hop) (net.Conn, *ConnectError) {
	a.step(StepDNS, hop, StepRunning)
	addrs := []string{c.Host}
	if _, perr := netip.ParseAddr(c.Host); perr != nil {
		resolved, err := a.s.net.LookupHost(ctx, c.Host)
		if err != nil || len(resolved) == 0 {
			return nil, a.fail(failure(ctx, StepDNS, hop, errcode.SSHConnectFailed, ph.fired.Load()))
		}
		addrs = resolved
	}
	a.step(StepDNS, hop, StepOK)
	a.step(StepTCP, hop, StepRunning)
	for i, addr := range addrs {
		if i >= 4 {
			break
		}
		conn, err := a.s.net.DialContext(ctx, "tcp", net.JoinHostPort(addr, strconv.Itoa(c.Port)))
		if err == nil {
			a.step(StepTCP, hop, StepOK)
			return conn, nil
		}
		if ctx.Err() != nil {
			break
		}
	}
	return nil, a.fail(failure(ctx, StepTCP, hop, errcode.SSHConnectFailed, ph.fired.Load()))
}

// hop runs the handshake and authentication against one server over the
// connection dial returns. A server that only has ssh-rsa host keys gets one
// more try with SHA-1 allowed and a warning (SSH-15).
func (a *attempt) hop(ctx context.Context, c *Config, b *body, hop Hop, dial func(context.Context) (net.Conn, error)) (*ssh.Client, error) {
	secret, err := a.s.resolveSecret(ctx, c, b, a.kept)
	if err != nil {
		return nil, err
	}
	defer clear(secret)
	method, agentConn, cerr := a.authMethod(ctx, c, secret, hop)
	if cerr != nil {
		return nil, a.fail(cerr)
	}
	if agentConn != nil {
		// Signing is finished once the handshake is; the agent socket is not
		// kept open.
		defer closeQuietly(agentConn)
	}
	checker, cerr := newHostKeyChecker(a.s.home, b.TrustedHostKeys, hop)
	if cerr != nil {
		return nil, a.fail(cerr)
	}
	addr := net.JoinHostPort(c.Host, strconv.Itoa(c.Port))
	for try := 0; ; try++ {
		client, err := a.handshake(ctx, c, addr, method, checker, dial, agentConn, try == 1, hop)
		if err == nil {
			return client, nil
		}
		var ce *ConnectError
		if try == 0 && errors.As(err, &ce) && ce.Step == StepHandshake && ce.noHostKeyAlgorithm {
			a.warn(WarningSHA1HostKey)
			continue
		}
		return nil, err
	}
}

func (a *attempt) handshake(ctx context.Context, c *Config, addr string, method ssh.AuthMethod, ck *hostKeyChecker,
	dial func(context.Context) (net.Conn, error), agentConn net.Conn, allowSHA1 bool, hop Hop,
) (*ssh.Client, error) {
	conn, err := dial(ctx)
	if err != nil {
		return nil, err
	}
	closers := []io.Closer{conn}
	if agentConn != nil {
		closers = append(closers, agentConn)
	}
	_, ph := a.s.startPhase(ctx, closers...)
	ck.reset()
	ck.step = func(step Step, st StepStatus) {
		if step == StepHostKey && st == StepRunning {
			a.step(StepHandshake, hop, StepOK)
		}
		a.step(step, hop, st)
	}
	a.step(StepHandshake, hop, StepRunning)
	sc, chans, reqs, herr := ssh.NewClientConn(conn, addr, &ssh.ClientConfig{
		User:              c.User,
		Auth:              []ssh.AuthMethod{method},
		HostKeyCallback:   ck.callback,
		HostKeyAlgorithms: ck.algorithms(addr, allowSHA1),
	})
	timedOut := ph.end()
	if herr != nil {
		closeQuietly(conn)
		return nil, a.fail(classify(ctx, herr, ck, timedOut, hop))
	}
	a.step(StepAuth, hop, StepOK)
	return ssh.NewClient(sc, chans, reqs), nil
}

// classify names the step a failed handshake failed at and gives it a coded,
// fixed-text error. The server's own words never travel in it.
func classify(ctx context.Context, err error, ck *hostKeyChecker, timedOut bool, hop Hop) *ConnectError {
	verdict, reached := ck.result()
	switch {
	case verdict != nil:
		return verdict
	case reached:
		return failure(ctx, StepAuth, hop, errcode.SSHAuthFailed, timedOut)
	default:
		e := failure(ctx, StepHandshake, hop, errcode.SSHConnectFailed, timedOut)
		e.noHostKeyAlgorithm = strings.Contains(err.Error(), "no common algorithm for host key")
		return e
	}
}

// authMethod builds the method for the configuration. A key file is read now,
// fresh, and zeroed once parsed (SSH-11). It never asks for agent forwarding
// or a pty (SSH-07): nothing here or in the tunnel calls for either.
func (a *attempt) authMethod(ctx context.Context, c *Config, secret []byte, hop Hop) (ssh.AuthMethod, net.Conn, *ConnectError) {
	switch c.Auth {
	case AuthKeyFile:
		m, err := a.keyMethod(c, secret, hop)
		return m, nil, err
	case AuthAgent:
		return a.agentMethod(ctx, hop)
	case AuthPassword:
		if len(secret) == 0 {
			return nil, nil, connectErr(StepAuth, hop, errcode.SSHPasswordRequired, "a password is required")
		}
		// The library takes a string, which cannot be zeroed; it lives as
		// long as the handshake.
		return ssh.PasswordCallback(func() (string, error) { return string(secret), nil }), nil, nil
	}
	return nil, nil, connectErr(StepAuth, hop, errcode.SSHInvalidConfig, "the authentication kind is not supported")
}

func (a *attempt) keyMethod(c *Config, secret []byte, hop Hop) (ssh.AuthMethod, *ConnectError) {
	path, err := expandKeyPath(c.KeyPath, a.s.home)
	if err != nil {
		return nil, connectErr(StepAuth, hop, errcode.CodeOf(err), "the key file path is not usable")
	}
	data, mode, err := readConfined(path, MaxKeyFileBytes)
	if err != nil {
		return nil, keyFileErr(err, hop)
	}
	defer clear(data)
	if widerThan0600(mode) {
		a.warn(WarningKeyFileMode)
	}
	signer, perr := ssh.ParsePrivateKey(data)
	var missing *ssh.PassphraseMissingError
	switch {
	case errors.As(perr, &missing):
		if len(secret) == 0 {
			return nil, connectErr(StepAuth, hop, errcode.SSHKeyUnlockRequired, "the key is protected by a passphrase")
		}
		signer, perr = ssh.ParsePrivateKeyWithPassphrase(data, secret)
		if perr != nil {
			return nil, connectErr(StepAuth, hop, errcode.SSHAuthFailed, "the key passphrase was refused")
		}
	case perr != nil:
		return nil, connectErr(StepAuth, hop, errcode.SSHKeyFileInvalid, "the key file is not a usable private key")
	}
	return ssh.PublicKeys(signer), nil
}

// keyFileErr keeps the code and the fixed message of a key file error; the
// message names at most the file's base name.
func keyFileErr(err error, hop Hop) *ConnectError {
	var coded *errcode.Error
	if errors.As(err, &coded) {
		return connectErr(StepAuth, hop, coded.Code(), coded.Message())
	}
	return connectErr(StepAuth, hop, errcode.SSHKeyFileInvalid, "the key file cannot be read")
}

func (a *attempt) agentMethod(ctx context.Context, hop Hop) (ssh.AuthMethod, net.Conn, *ConnectError) {
	sock := ""
	if a.s.agent != nil {
		sock = a.s.agent()
	}
	if sock == "" {
		return nil, nil, connectErr(StepAuth, hop, errcode.SSHAuthFailed, "no ssh-agent is available")
	}
	pctx, ph := a.s.startPhase(ctx)
	conn, err := a.s.net.DialContext(pctx, "unix", sock)
	timedOut := ph.end()
	if err != nil {
		return nil, nil, failure(ctx, StepAuth, hop, errcode.SSHAuthFailed, timedOut)
	}
	return ssh.PublicKeysCallback(agent.NewClient(conn).Signers), conn, nil
}
