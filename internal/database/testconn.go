package database

import (
	"context"
	"errors"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// Step is one stage of a connection test, in the order Test reports them
// (database.mdx §5).
type Step string

// The steps.
const (
	StepTunnel   Step = "TUNNEL"
	StepTCP      Step = "TCP"
	StepSSL      Step = "SSL"
	StepAuth     Step = "AUTH"
	StepDatabase Step = "DATABASE"
	StepQuery    Step = "QUERY"
)

// StepStatus is the outcome of a step.
type StepStatus string

// The step statuses.
const (
	StatusOK     StepStatus = "ok"
	StatusFailed StepStatus = "failed"
)

// StepEvent is the progress of one step. It carries a code, never a host, a
// user or a password.
type StepEvent struct {
	Step   Step
	Status StepStatus
	Code   errcode.Code
	// TunnelCode is the code the SSH service gave for a failed tunnel step.
	TunnelCode string
}

// TestInput is a connection to test as the form shows it; it need not be saved.
// With Config.ID set, a secret left out falls back to the stored one.
type TestInput struct {
	Config      Connection
	WorkspaceID string
	Secrets     Secrets
	PendingID   string
}

// TestResult closes a test. A failed step is a result, not an error.
type TestResult struct {
	OK     bool
	Failed *StepEvent
	// ServerVersion is the version the server reported, cleaned and cut.
	ServerVersion string
	// ServerMessage is the server's error text after scrubbing (untrusted).
	ServerMessage string
}

// beginTest registers a running test so a vault lock can cancel it.
func (s *Service) beginTest(ctx context.Context) (context.Context, func()) {
	tctx, cancel := context.WithCancel(ctx)
	s.memMu.Lock()
	s.testSeq++
	seq := s.testSeq
	s.tests[seq] = cancel
	s.memMu.Unlock()
	return tctx, func() {
		s.memMu.Lock()
		delete(s.tests, seq)
		s.memMu.Unlock()
		cancel()
	}
}

func (s *Service) cancelTests() {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	for _, cancel := range s.tests {
		cancel()
	}
}

// prepareTest validates the form's connection as a test needs it: the name and
// the environment label are not needed to try a connection.
func prepareTest(in *TestInput) (Connection, error) {
	c := in.Config
	if c.Name == "" {
		c.Name = "test"
	}
	if c.EnvLabel == "" {
		c.EnvLabel = "dev"
	}
	if c.Scope.Kind == "" {
		c.Scope = Scope{Kind: ScopeGlobal}
		if in.WorkspaceID != "" {
			c.Scope = Scope{Kind: ScopeWorkspace, WorkspaceID: in.WorkspaceID}
		}
	}
	return c, normalize(&c)
}

// testSecrets picks the secrets of a test: what the request carries, then the
// parsed URL's password (only for the host and port it was parsed for), then the
// stored ones of a saved connection (only for the same endpoint).
func (s *Service) testSecrets(ctx context.Context, in *TestInput, c *Connection) (password, keyPassword []byte, err error) {
	password, keyPassword = []byte(in.Secrets.Password.Reveal()), []byte(in.Secrets.KeyPassword.Reveal())
	if len(password) == 0 {
		// A mismatch is not an error of the request: no password is released
		// and the test reports that it needs one.
		if pending, pendErr := s.peekPending(in.PendingID, c); pendErr == nil {
			password = pending
		}
	}
	needPassword := len(password) == 0 && c.Auth == AuthUserPassword
	needKey := len(keyPassword) == 0 && c.SSL.KeyPath != ""
	if c.ID == "" || (!needPassword && !needKey) {
		return password, keyPassword, nil
	}
	if err = s.storedFallback(ctx, in.WorkspaceID, c, &password, &keyPassword, needPassword, needKey); err != nil {
		clear(password)
		clear(keyPassword)
		return nil, nil, err
	}
	return password, keyPassword, nil
}

// sslRank orders the SSL modes by what they verify.
func sslRank(m SSLMode) int {
	ranks := [...]SSLMode{SSLDisable, SSLRequire, SSLVerifyCA, SSLVerifyFull}
	for i, r := range ranks {
		if r == m {
			return i
		}
	}
	return -1
}

// sameEndpoint reports whether a test of form c would send a stored password to
// the endpoint it was stored for: the same engine, host, port, user, tunnel, CA and
// client certificate files, and an SSL mode that verifies at least as much.
func sameEndpoint(form, stored *Connection) bool {
	return form.Engine == stored.Engine && form.Host == stored.Host && form.Port == stored.Port &&
		form.User == stored.User && form.SSHConfigID == stored.SSHConfigID && form.SSL.KeyPath == stored.SSL.KeyPath &&
		form.SSL.CAPath == stored.SSL.CAPath && form.SSL.CertPath == stored.SSL.CertPath &&
		sslRank(form.SSL.Mode) >= sslRank(stored.SSL.Mode)
}

// storedFallback fills the missing secrets of a saved connection from where its
// stored save mode keeps them, unless the form points somewhere else than the
// stored connection does: then nothing is filled and the test asks for a
// password.
func (s *Service) storedFallback(ctx context.Context, workspaceID string, c *Connection, password, keyPassword *[]byte, needPassword, needKey bool) error {
	r, err := loadVisible(ctx, s.db, c.ID, workspaceID)
	if err != nil {
		return err
	}
	stored, b, err := s.open(&r)
	if err != nil {
		return err
	}
	if !sameEndpoint(c, &stored) {
		return nil
	}
	if needPassword {
		if *password, err = s.resolveSecret(ctx, &stored, &b, kindPassword); err != nil {
			return err
		}
	}
	if needKey {
		if *keyPassword, err = s.resolveSecret(ctx, &stored, &b, kindKeyPassword); err != nil {
			return err
		}
	}
	return nil
}

// Test connects step by step: the tunnel, TCP, SSL, authentication, the
// database, then SELECT 1 (database.mdx §5). emit gets each step as it ends and
// may be nil. It never returns the password or the DSN, and the server's text
// only after scrubbing.
func (s *Service) Test(ctx context.Context, in *TestInput, emit func(StepEvent)) (TestResult, error) {
	if emit == nil {
		emit = func(StepEvent) {}
	}
	c, err := prepareTest(in)
	if err != nil {
		return TestResult{}, err
	}
	if _, err = s.requireUnlocked(); err != nil {
		return TestResult{}, err
	}
	tctx, end := s.beginTest(ctx)
	defer end()
	if err = s.checkSSH(tctx, &c); err != nil {
		return TestResult{}, err
	}
	password, keyPassword, err := s.testSecrets(tctx, in, &c)
	if err != nil {
		return TestResult{}, err
	}
	defer clear(keyPassword)
	if c.Auth == AuthUserPassword && len(password) == 0 {
		clear(password)
		failed := StepEvent{Step: StepAuth, Status: StatusFailed, Code: errcode.DatabasePasswordRequired}
		emit(failed)
		return TestResult{Failed: &failed}, nil
	}
	res := s.runTest(tctx, &c, in.WorkspaceID, password, keyPassword, emit)
	if tctx.Err() != nil && ctx.Err() == nil {
		// A lock cancelled the test: say so instead of reporting a step.
		return TestResult{}, errcode.New(errcode.FailedPrecondition, "vault is locked")
	}
	return res, nil
}

// runTest runs the steps. It owns password and zeroes it.
func (s *Service) runTest(ctx context.Context, c *Connection, workspaceID string, password, keyPassword []byte, emit func(StepEvent)) TestResult {
	// The spec aliases password when the connection uses one; clearing here
	// also covers an auth none test that was given a password it never used.
	defer clear(password)
	fail := func(ev StepEvent, ce *ConnectError) TestResult {
		ev.Status = StatusFailed
		emit(ev)
		res := TestResult{Failed: &ev}
		if ce != nil {
			res.ServerMessage = ce.ServerMessage
		}
		return res
	}
	t, err := s.forward(ctx, c, workspaceID, 1)
	if err != nil {
		var ce *ConnectError
		errors.As(err, &ce)
		return fail(StepEvent{Step: StepTunnel, Code: errcode.DatabaseTunnelFailed, TunnelCode: tunnelCodeOf(ce)}, nil)
	}
	defer t.closeTunnel()
	if c.SSHConfigID != "" {
		emit(StepEvent{Step: StepTunnel, Status: StatusOK})
	}
	if ev, ok := s.probeTCP(ctx, &t); !ok {
		return fail(ev, nil)
	}
	emit(StepEvent{Step: StepTCP, Status: StatusOK})
	h, spec, release, ce := s.openForTest(ctx, c, &t, password, keyPassword)
	if ce != nil {
		return fail(StepEvent{Step: stepOfCode(errcode.CodeOf(ce)), Code: errcode.CodeOf(ce)}, ce)
	}
	defer closeHandle(h, spec, release)
	for _, st := range []Step{StepSSL, StepAuth, StepDatabase} {
		emit(StepEvent{Step: st, Status: StatusOK})
	}
	pctx, cancel := context.WithTimeout(ctx, ConnectTimeout)
	defer cancel()
	info, err := h.Ping(pctx)
	if err != nil {
		var pe *ConnectError
		errors.As(err, &pe)
		return fail(StepEvent{Step: StepQuery, Code: errcode.CodeOf(err)}, pe)
	}
	emit(StepEvent{Step: StepQuery, Status: StatusOK})
	return TestResult{OK: true, ServerVersion: info.Version}
}

func tunnelCodeOf(ce *ConnectError) string {
	if ce == nil {
		return ""
	}
	return ce.TunnelCode
}

// probeTCP dials the target once and closes it. A failure is the TCP step.
func (s *Service) probeTCP(ctx context.Context, t *target) (StepEvent, bool) {
	dctx, cancel := context.WithTimeout(ctx, ConnectTimeout)
	defer cancel()
	conn, err := s.net.DialContext(dctx, "tcp", t.addr)
	if err != nil {
		code, _ := classifyTransport(err)
		if code == "" || code == errcode.DatabaseTLSFailed {
			code = errcode.DatabaseUnreachable
		}
		return StepEvent{Step: StepTCP, Status: StatusFailed, Code: code}, false
	}
	closeQuietly(conn)
	return StepEvent{}, true
}

// openForTest connects through the already open target. It owns password: on
// success the spec holds it, on failure it is zeroed.
func (s *Service) openForTest(ctx context.Context, c *Connection, t *target, password, keyPassword []byte) (Handle, *Spec, func(), *ConnectError) {
	drv, err := s.driverFor(c.Engine)
	if err != nil {
		clear(password)
		return nil, nil, nil, newConnectError(errcode.DatabaseUnreachable, "", &Spec{})
	}
	spec, err := s.spec(c, t, password, keyPassword, nil)
	if err != nil {
		clear(password)
		return nil, nil, nil, fileError(err)
	}
	octx, cancel := context.WithTimeout(ctx, ConnectTimeout)
	defer cancel()
	h, err := drv.Open(octx, spec)
	if err != nil {
		clear(password)
		var ce *ConnectError
		if !errors.As(err, &ce) {
			ce = newConnectError(errcode.DatabaseUnreachable, "", spec)
		}
		return nil, nil, nil, ce
	}
	return h, spec, nil, nil
}

// fileError turns a certificate or key file failure into a connect error; it
// belongs to the SSL step.
func fileError(err error) *ConnectError {
	var coded *errcode.Error
	if errors.As(err, &coded) {
		return &ConnectError{err: coded}
	}
	return newConnectError(errcode.DatabaseTLSFailed, "", &Spec{})
}

// stepOfCode says which step a connection failure belongs to. TCP is the
// fallback: a connection that dies or times out during the handshake.
func stepOfCode(code errcode.Code) Step {
	if code == errcode.DatabaseTLSFailed || code == errcode.DatabaseFileInvalid {
		return StepSSL
	}
	if code == errcode.DatabaseAuthFailed {
		return StepAuth
	}
	if code == errcode.DatabaseDBNotFound {
		return StepDatabase
	}
	return StepTCP
}
