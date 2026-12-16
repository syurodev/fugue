package apiclient

import (
	"context"
	"crypto/rand"
	"fmt"
	"math/big"
	"strconv"
	"strings"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/redact"
)

const randomIntBound = 1000

// MaxResolvedBytes caps the total bytes emitted by template substitution
// across all fields of a single ResolveDisplay or ResolveSend call (4 MiB).
const MaxResolvedBytes = 4 << 20

type resolveBudget struct {
	remaining int
}

func newResolveBudget() *resolveBudget {
	return &resolveBudget{remaining: MaxResolvedBytes}
}

// take reserves n bytes from the remaining resolution budget without overflow.
func (b *resolveBudget) take(n int) error {
	if b == nil {
		return nil
	}
	if n > b.remaining {
		return errcode.New(errcode.APIClientLimitExceeded, "resolved request exceeds maximum size")
	}
	b.remaining -= n
	return nil
}

// Resolver substitutes {{name}} template variables using only request, folder
// (child wins), environment, and pure dynamic variables (AC-16, API-E01).
// It never reads process env, files or commands.
type Resolver struct {
	clk       clock.Clock
	ids       ids.Generator
	randomInt func(max int) (int, error)
}

// NewResolver creates a Resolver with injected clock, ID and randomness ports.
func NewResolver(clk clock.Clock, gen ids.Generator, rng func(max int) (int, error)) *Resolver {
	if clk == nil {
		clk = clock.Real{}
	}
	if gen == nil {
		gen = ids.NewUUIDv7(clk, ids.CryptoRandom{})
	}
	if rng == nil {
		rng = randomIntFromPort(ids.CryptoRandom{})
	}
	return &Resolver{clk: clk, ids: gen, randomInt: rng}
}

type idsRandReader struct{ src ids.Random }

func (a idsRandReader) Read(p []byte) (int, error) {
	if err := a.src.Read(p); err != nil {
		return 0, fmt.Errorf("read random bytes: %w", err)
	}
	return len(p), nil
}

func randomIntFromPort(src ids.Random) func(maxVal int) (int, error) {
	return func(maxVal int) (int, error) {
		if maxVal <= 1 {
			return 0, nil
		}
		n, err := rand.Int(idsRandReader{src: src}, big.NewInt(int64(maxVal)))
		if err != nil {
			return 0, errcode.Wrap(errcode.Internal, "generate random int", err)
		}
		return int(n.Int64()), nil
	}
}

// DisplayView is the resolved preview safe to return to the UI. Secret
// variables remain as {{name}} placeholders and are listed in SecretVariables.
type DisplayView struct {
	Protocol        string
	Method          string
	URL             string
	Query           []KeyValue
	Headers         []KeyValue
	Body            *Body
	Auth            *Auth
	SecretVariables []string
}

// SendView is the fully resolved request prepared inside the host for a send.
// Secret values are held as redact.Secret and collected in UsedSecrets for
// redaction.
type SendView struct {
	Protocol      string
	Method        string
	URL           redact.Secret
	Query         []SecretKeyValue
	Headers       []SecretKeyValue
	BodyKind      string
	BodyText      redact.Secret
	BodyForm      []SecretKeyValue
	BodyMultipart []SecretMultipartPart
	BodyFilePath  string
	Auth          *SecretAuth
	UsedSecrets   []redact.Secret
}

// SecretKeyValue is a resolved key/value pair whose value may contain a secret.
type SecretKeyValue struct {
	Key     string
	Value   redact.Secret
	Enabled bool
}

// SecretAuth holds resolved authentication values wrapped in redact.Secret.
type SecretAuth struct {
	Type        string
	Username    string
	Password    redact.Secret
	Token       redact.Secret
	APIKeyName  string
	APIKeyValue redact.Secret
	APIKeyIn    string
}

type varEntry struct {
	value       string
	secret      bool
	secretRef   string
	secretScope string
}

// buildVarScope merges variables in reverse priority so higher-priority scopes
// win: environment < root folder < ... < nearest folder < request.
// folders must be ordered from root to nearest parent folder.
func buildVarScope(req *Request, folders []Folder, env *Environment) map[string]varEntry {
	scope := make(map[string]varEntry)
	if env != nil {
		for _, v := range env.Variables {
			scope[v.Name] = varEntry{
				value:       v.Value,
				secret:      v.Secret,
				secretRef:   v.SecretRef,
				secretScope: v.SecretScope,
			}
		}
	}
	for _, f := range folders {
		for _, v := range f.Variables {
			scope[v.Name] = varEntry{value: v.Value}
		}
	}
	if req != nil {
		for _, v := range req.Variables {
			scope[v.Name] = varEntry{value: v.Value}
		}
	}
	return scope
}

func resolveEffectiveAuth(req *Request, folders []Folder) *Auth {
	if req != nil && req.Auth != nil && req.Auth.Type != "" && req.Auth.Type != AuthInherit {
		return req.Auth
	}
	for i := len(folders) - 1; i >= 0; i-- {
		a := folders[i].Auth
		if a != nil && a.Type != "" && a.Type != AuthInherit {
			return a
		}
	}
	return nil
}

func mergeHeaders(folders []Folder, reqHeaders []KeyValue) []KeyValue {
	var out []KeyValue
	index := make(map[string]int)
	add := func(list []KeyValue) {
		for _, h := range list {
			k := strings.ToLower(strings.TrimSpace(h.Key))
			if idx, ok := index[k]; ok {
				out[idx] = h
			} else {
				index[k] = len(out)
				out = append(out, h)
			}
		}
	}
	for _, f := range folders {
		add(f.Headers)
	}
	add(reqHeaders)
	return out
}

func (r *Resolver) dynamicVar(name string) (string, bool, error) {
	switch name {
	case "$uuid":
		id, err := r.ids.NewID()
		if err != nil {
			return "", true, errcode.Wrap(errcode.Internal, "generate uuid", err)
		}
		return id, true, nil
	case "$timestamp":
		return strconv.FormatInt(r.clk.Now().UTC().Unix(), 10), true, nil
	case "$isoTimestamp":
		return r.clk.Now().UTC().Format(time.RFC3339), true, nil
	case "$randomInt":
		n, err := r.randomInt(randomIntBound)
		if err != nil {
			return "", true, err
		}
		return strconv.Itoa(n), true, nil
	default:
		return "", false, nil
	}
}

// substitute replaces {{name}} occurrences using lookup. Unknown variables
// return errcode.APIClientMissingVariable naming the variable.
func substitute(input string, lookup func(name string) (string, error)) (string, error) {
	return substituteWithBudget(input, lookup, newResolveBudget())
}

func substituteWithBudget(input string, lookup func(name string) (string, error), budget *resolveBudget) (string, error) {
	if !strings.Contains(input, "{{") {
		if err := budget.take(len(input)); err != nil {
			return "", err
		}
		return input, nil
	}
	matches := varRefAny.FindAllStringSubmatchIndex(input, -1)
	if len(matches) == 0 {
		if err := budget.take(len(input)); err != nil {
			return "", err
		}
		return input, nil
	}
	var out strings.Builder
	last := 0
	for _, m := range matches {
		literal := input[last:m[0]]
		if err := budget.take(len(literal)); err != nil {
			return "", err
		}
		out.WriteString(literal)
		name := input[m[2]:m[3]]
		val, err := lookup(name)
		if err != nil {
			return "", err
		}
		if err := budget.take(len(val)); err != nil {
			return "", err
		}
		out.WriteString(val)
		last = m[1]
	}
	tail := input[last:]
	if err := budget.take(len(tail)); err != nil {
		return "", err
	}
	out.WriteString(tail)
	return out.String(), nil
}

// ResolveDisplay builds the display view for UI preview. Secret variables stay
// as {{name}} and the vault/SecretPort is never touched.
func (r *Resolver) ResolveDisplay(req *Request, folders []Folder, env *Environment) (DisplayView, error) {
	if req == nil {
		return DisplayView{}, errcode.New(errcode.APIClientInvalid, "request is required")
	}
	httpTarget, ok := httpTargetOf(req)
	if !ok {
		return DisplayView{}, errcode.New(errcode.APIClientUnsupportedProtocol, fmt.Sprintf("protocol %q is not supported yet", req.Protocol))
	}
	scope := buildVarScope(req, folders, env)
	lookup, secretNames := r.displayLookup(scope)
	budget := newResolveBudget()
	subst := func(s string) (string, error) { return substituteWithBudget(s, lookup, budget) }
	view, err := buildDisplayView(req, folders, &httpTarget, subst)
	if err != nil {
		return DisplayView{}, err
	}
	view.SecretVariables = *secretNames
	return view, nil
}

func (r *Resolver) displayLookup(scope map[string]varEntry) (func(string) (string, error), *[]string) {
	secretSeen := make(map[string]bool)
	var secretNames []string
	fn := func(name string) (string, error) {
		if strings.HasPrefix(name, "$") {
			val, ok, err := r.dynamicVar(name)
			if err != nil {
				return "", err
			}
			if ok {
				return val, nil
			}
			return "", errcode.New(errcode.APIClientMissingVariable, fmt.Sprintf("unknown dynamic variable %q", name))
		}
		entry, ok := scope[name]
		if !ok {
			return "", errcode.New(errcode.APIClientMissingVariable, fmt.Sprintf("variable %q is not defined", name))
		}
		if entry.secret {
			if !secretSeen[name] {
				secretSeen[name] = true
				secretNames = append(secretNames, name)
			}
			return "{{" + name + "}}", nil
		}
		return entry.value, nil
	}
	return fn, &secretNames
}

func buildDisplayView(req *Request, folders []Folder, httpTarget *HTTPTarget, subst func(string) (string, error)) (DisplayView, error) {
	resolvedURL, err := subst(httpTarget.URL)
	if err != nil {
		return DisplayView{}, err
	}
	query, err := substituteKV(httpTarget.Query, subst)
	if err != nil {
		return DisplayView{}, err
	}
	headers, err := substituteKV(mergeHeaders(folders, httpTarget.Headers), subst)
	if err != nil {
		return DisplayView{}, err
	}
	var body *Body
	if httpTarget.Body != nil {
		body, err = substituteBody(httpTarget.Body, subst)
		if err != nil {
			return DisplayView{}, err
		}
	}
	var auth *Auth
	if eff := resolveEffectiveAuth(req, folders); eff != nil {
		auth, err = substituteAuth(eff, subst)
		if err != nil {
			return DisplayView{}, err
		}
	}
	return DisplayView{
		Protocol: req.Protocol,
		Method:   httpTarget.Method,
		URL:      resolvedURL,
		Query:    query,
		Headers:  headers,
		Body:     body,
		Auth:     auth,
	}, nil
}

// ResolveSend builds the host-internal send view. Every referenced secret
// variable is opened via secretPort as redact.Secret and collected in
// UsedSecrets. A locked vault returns APIClientVaultLocked naming the variable.
func (r *Resolver) ResolveSend(ctx context.Context, workspaceID string, req *Request, folders []Folder, env *Environment, secretPort SecretPort) (SendView, error) {
	if req == nil {
		return SendView{}, errcode.New(errcode.APIClientInvalid, "request is required")
	}
	httpTarget, ok := httpTargetOf(req)
	if !ok {
		return SendView{}, errcode.New(errcode.APIClientUnsupportedProtocol, fmt.Sprintf("protocol %q is not supported yet", req.Protocol))
	}
	lookup, used := r.sendLookup(ctx, workspaceID, buildVarScope(req, folders, env), secretPort)
	budget := newResolveBudget()
	subst := func(s string) (string, error) { return substituteWithBudget(s, lookup, budget) }
	view, err := buildSendView(req, folders, &httpTarget, subst)
	if err != nil {
		return SendView{}, err
	}
	view.UsedSecrets = *used
	return view, nil
}

func (r *Resolver) sendLookup(ctx context.Context, workspaceID string, scope map[string]varEntry, secretPort SecretPort) (func(string) (string, error), *[]redact.Secret) {
	opened := make(map[string]redact.Secret)
	var usedSecrets []redact.Secret
	fn := func(name string) (string, error) {
		if strings.HasPrefix(name, "$") {
			val, ok, err := r.dynamicVar(name)
			if err != nil {
				return "", err
			}
			if ok {
				return val, nil
			}
			return "", errcode.New(errcode.APIClientMissingVariable, fmt.Sprintf("unknown dynamic variable %q", name))
		}
		entry, ok := scope[name]
		if !ok {
			return "", errcode.New(errcode.APIClientMissingVariable, fmt.Sprintf("variable %q is not defined", name))
		}
		if !entry.secret {
			return entry.value, nil
		}
		return openCachedSecret(ctx, workspaceID, name, entry, secretPort, opened, &usedSecrets)
	}
	return fn, &usedSecrets
}

func openCachedSecret(ctx context.Context, workspaceID, name string, entry varEntry, secretPort SecretPort, opened map[string]redact.Secret, used *[]redact.Secret) (string, error) {
	if cached, ok := opened[name]; ok {
		return cached.Reveal(), nil
	}
	if secretPort == nil {
		return "", errcode.New(errcode.APIClientSecretNotFound, fmt.Sprintf("secret variable %q cannot be opened: secret store unavailable", name))
	}
	sec, err := secretPort.OpenSecret(ctx, workspaceID, entry.secretScope, entry.secretRef)
	if err != nil {
		if errcode.CodeOf(err) == errcode.APIClientVaultLocked {
			return "", errcode.New(errcode.APIClientVaultLocked, fmt.Sprintf("vault is locked; unlock the vault to resolve secret variable %q", name))
		}
		return "", errcode.New(errcode.APIClientSecretNotFound, fmt.Sprintf("secret variable %q could not be opened", name))
	}
	opened[name] = sec
	*used = append(*used, sec)
	return sec.Reveal(), nil
}

func buildSendView(req *Request, folders []Folder, httpTarget *HTTPTarget, subst func(string) (string, error)) (SendView, error) {
	resolvedURL, err := subst(httpTarget.URL)
	if err != nil {
		return SendView{}, err
	}
	query, err := substituteSecretKV(httpTarget.Query, subst)
	if err != nil {
		return SendView{}, err
	}
	headers, err := substituteSecretKV(mergeHeaders(folders, httpTarget.Headers), subst)
	if err != nil {
		return SendView{}, err
	}
	view := SendView{
		Protocol: req.Protocol,
		Method:   httpTarget.Method,
		URL:      redact.NewSecret(resolvedURL),
		Query:    query,
		Headers:  headers,
	}
	if bodyErr := populateSendBody(&view, httpTarget.Body, subst); bodyErr != nil {
		return SendView{}, bodyErr
	}
	if eff := resolveEffectiveAuth(req, folders); eff != nil {
		view.Auth, err = substituteSecretAuth(eff, subst)
		if err != nil {
			return SendView{}, err
		}
	}
	return view, nil
}

func populateSendBody(view *SendView, body *Body, subst func(string) (string, error)) error {
	if body == nil {
		return nil
	}
	view.BodyKind = body.Kind
	view.BodyFilePath = body.FilePath
	var err error
	if body.Text != "" {
		text, terr := subst(body.Text)
		if terr != nil {
			return terr
		}
		view.BodyText = redact.NewSecret(text)
	}
	if len(body.Form) > 0 {
		view.BodyForm, err = substituteSecretKV(body.Form, subst)
		if err != nil {
			return err
		}
	}
	if len(body.Multipart) > 0 {
		view.BodyMultipart, err = substituteSecretMultipart(body.Multipart, subst)
		if err != nil {
			return err
		}
	}
	return nil
}
