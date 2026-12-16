package apiclient

import (
	"context"
	"fmt"
	"net/url"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// CheckSecretBindings enforces AC-21 before any secret is opened from
// SecretPort: every secret variable referenced by the request must have an
// approved (workspace, environment, variable, secret_ref, secret_scope) record
// in SecretBindingPort. The error message names the secret and the receiving
// host(s) and never includes a secret value.
func CheckSecretBindings(ctx context.Context, workspaceID, envName string, env *Environment, display *DisplayView, bindings SecretBindingPort) error {
	if env == nil || display == nil || len(display.SecretVariables) == 0 {
		return nil
	}
	envVars := secretEnvVars(env)
	unapproved, err := collectUnapprovedBindings(ctx, workspaceID, envName, display.SecretVariables, envVars, bindings)
	if err != nil {
		return err
	}
	if len(unapproved) == 0 {
		return nil
	}
	hostDesc := strings.Join(receivingHosts(display.URL), ", ")
	if hostDesc == "" {
		hostDesc = "unknown host"
	}
	return errcode.New(
		errcode.APIClientSecretBindingUnapproved,
		fmt.Sprintf("secret binding approval required for environment %q: %s would be sent to %s", envName, strings.Join(unapproved, ", "), hostDesc),
	)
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

func collectUnapprovedBindings(ctx context.Context, wsID, envName string, names []string, envVars map[string]EnvVariable, bindings SecretBindingPort) ([]string, error) {
	var unapproved []string
	for _, varName := range names {
		v, ok := envVars[varName]
		if !ok {
			continue
		}
		approved, err := isBindingApproved(ctx, wsID, envName, v, bindings)
		if err != nil {
			return nil, err
		}
		if !approved {
			unapproved = append(unapproved, fmt.Sprintf("%s (ref=%s, scope=%s)", v.Name, v.SecretRef, v.SecretScope))
		}
	}
	return unapproved, nil
}

func isBindingApproved(ctx context.Context, wsID, envName string, v EnvVariable, bindings SecretBindingPort) (bool, error) {
	if bindings == nil {
		return false, nil
	}
	ok, err := bindings.IsSecretBindingApproved(ctx, wsID, envName, v.Name, v.SecretRef, v.SecretScope)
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
