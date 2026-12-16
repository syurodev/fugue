package apiclient

import (
	"context"
	"fmt"
	"net/url"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// UnapprovedBinding holds structured metadata for one unapproved AC-21 binding.
// It never contains a secret value.
type UnapprovedBinding struct {
	Variable  string
	SecretRef string
	Scope     string
	Root      string
	Hosts     []string
}

// SecretBindingError wraps an APIClientSecretBindingUnapproved errcode.Error
// with structured binding details for callers and UI prompts.
type SecretBindingError struct {
	base     *errcode.Error
	Bindings []UnapprovedBinding
}

// Error implements error.
func (e *SecretBindingError) Error() string { return e.base.Error() }

// Unwrap returns the underlying typed errcode.Error.
func (e *SecretBindingError) Unwrap() error { return e.base }

// CheckSecretBindings enforces AC-21 before any secret is opened from
// SecretPort: every secret variable referenced by the request must have an
// approved (workspace, root, environment, variable, secret_ref, secret_scope)
// record in SecretBindingPort. The error names the root, the secret, and the
// receiving host(s) and never includes a secret value.
func CheckSecretBindings(ctx context.Context, workspaceID, rootName, envName string, env *Environment, display *DisplayView, bindings SecretBindingPort) error {
	if env == nil || display == nil || len(display.SecretVariables) == 0 {
		return nil
	}
	envVars := secretEnvVars(env)
	hosts := receivingHosts(display.URL)
	unapproved, err := collectUnapprovedBindings(ctx, workspaceID, rootName, envName, display.SecretVariables, envVars, hosts, bindings)
	if err != nil {
		return err
	}
	if len(unapproved) == 0 {
		return nil
	}
	hostDesc := strings.Join(hosts, ", ")
	if hostDesc == "" {
		hostDesc = "unknown host"
	}
	parts := make([]string, len(unapproved))
	for i := range unapproved {
		parts[i] = formatUnapprovedBinding(&unapproved[i])
	}
	base := errcode.New(
		errcode.APIClientSecretBindingUnapproved,
		fmt.Sprintf("secret binding approval required for root %q environment %q: %s would be sent to %s", rootName, envName, strings.Join(parts, ", "), hostDesc),
	)
	return &SecretBindingError{base: base, Bindings: unapproved}
}

func formatUnapprovedBinding(u *UnapprovedBinding) string {
	refName := u.SecretRef
	return fmt.Sprintf("%s (ref=%s, scope=%s)", u.Variable, refName, u.Scope)
}

func secretEnvVars(env *Environment) map[string]EnvVariable {
	envVars := make(map[string]EnvVariable, len(env.Variables))
	for _, v := range env.Variables {
		if v.Secret {
			envVars[v.Name] = v
		}
	}
	return envVars
}

func collectUnapprovedBindings(ctx context.Context, wsID, rootName, envName string, names []string, envVars map[string]EnvVariable, hosts []string, bindings SecretBindingPort) ([]UnapprovedBinding, error) {
	var unapproved []UnapprovedBinding
	for _, varName := range names {
		v, ok := envVars[varName]
		if !ok {
			continue
		}
		approved, err := isBindingApproved(ctx, wsID, rootName, envName, v, bindings)
		if err != nil {
			return nil, err
		}
		if !approved {
			refName := v.SecretRef
			scopeName := v.SecretScope
			unapproved = append(unapproved, UnapprovedBinding{
				Variable:  v.Name,
				SecretRef: refName,
				Scope:     scopeName,
				Root:      rootName,
				Hosts:     hosts,
			})
		}
	}
	return unapproved, nil
}

func isBindingApproved(ctx context.Context, wsID, rootName, envName string, v EnvVariable, bindings SecretBindingPort) (bool, error) {
	if bindings == nil {
		return false, nil
	}
	ok, err := bindings.IsSecretBindingApproved(ctx, wsID, rootName, envName, v.Name, v.SecretRef, v.SecretScope)
	if err != nil {
		return false, errcode.Wrap(errcode.CodeOf(err), "check secret binding approval", err)
	}
	return ok, nil
}

func receivingHosts(displayURL string) []string {
	u, err := url.Parse(displayURL)
	if err != nil || u.Host == "" {
		return nil
	}
	return []string{u.Host}
}
