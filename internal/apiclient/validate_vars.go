package apiclient

import (
	"fmt"
	"strings"
	"unicode"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/secrets"
)

func validateVariables(vars []Variable) error {
	seen := make(map[string]bool, len(vars))
	for _, v := range vars {
		if !varNameRe.MatchString(v.Name) {
			return errcode.New(errcode.APIClientInvalid, fmt.Sprintf("invalid variable name %q", v.Name))
		}
		if seen[v.Name] {
			return errcode.New(errcode.APIClientInvalid, fmt.Sprintf("duplicate variable name %q", v.Name))
		}
		seen[v.Name] = true
		if len(secrets.Find(v.Value)) > 0 {
			return errcode.New(
				errcode.APIClientContainsSecret,
				fmt.Sprintf("variable %q appears to contain a literal secret; use a secret variable backed by secret_ref instead", v.Name),
			)
		}
	}
	return nil
}

func validateEnvVariables(vars []EnvVariable) error {
	seen := make(map[string]bool, len(vars))
	for _, v := range vars {
		if !varNameRe.MatchString(v.Name) {
			return errcode.New(errcode.APIClientInvalid, fmt.Sprintf("invalid variable name %q", v.Name))
		}
		if seen[v.Name] {
			return errcode.New(errcode.APIClientInvalid, fmt.Sprintf("duplicate variable name %q", v.Name))
		}
		seen[v.Name] = true
		if err := validateEnvVariable(v); err != nil {
			return err
		}
	}
	return nil
}

func validateEnvVariable(v EnvVariable) error {
	if !v.Secret {
		if v.SecretRef != "" {
			return errcode.New(errcode.APIClientInvalid, fmt.Sprintf("variable %q specifies secret_ref but secret is not true", v.Name))
		}
		if len(secrets.Find(v.Value)) > 0 {
			return errcode.New(
				errcode.APIClientContainsSecret,
				fmt.Sprintf("variable %q appears to contain a literal secret; mark it secret: true with secret_ref instead", v.Name),
			)
		}
		return nil
	}
	if v.Value != "" {
		return errcode.New(errcode.APIClientContainsSecret, fmt.Sprintf("secret variable %q must not have a value; keep only secret_ref", v.Name))
	}
	if strings.TrimSpace(v.SecretRef) == "" {
		return errcode.New(errcode.APIClientInvalid, fmt.Sprintf("secret variable %q must specify secret_ref", v.Name))
	}
	if v.SecretScope != "" && v.SecretScope != "global" && v.SecretScope != "workspace" {
		return errcode.New(errcode.APIClientInvalid, fmt.Sprintf("secret variable %q has invalid secret_scope", v.Name))
	}
	return nil
}

func validateNoControl(what, s string) error {
	if !utf8.ValidString(s) {
		return errcode.New(errcode.APIClientInvalid, what+" must be valid UTF-8")
	}
	for _, r := range s {
		if unicode.IsControl(r) || unicode.Is(unicode.Cf, r) {
			return errcode.New(errcode.APIClientInvalid, what+" must not contain control or format characters")
		}
	}
	return nil
}

func missingVariableErr(dynamic bool, name string) error {
	if !varRefNameRe.MatchString(name) {
		if dynamic {
			return errcode.New(errcode.APIClientMissingVariable, "unknown dynamic variable")
		}
		return errcode.New(errcode.APIClientMissingVariable, "referenced variable is not defined")
	}
	if dynamic {
		return errcode.New(errcode.APIClientMissingVariable, fmt.Sprintf("unknown dynamic variable %q", name))
	}
	return errcode.New(errcode.APIClientMissingVariable, fmt.Sprintf("variable %q is not defined", name))
}
