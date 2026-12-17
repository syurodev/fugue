package argocd

import "github.com/syurodev/fugue/internal/platform/errcode"

// invalid is an argocd.invalid_profile error. The message names the field,
// never a value.
func invalid(msg string) error { return errcode.New(errcode.ArgoCDInvalidProfile, msg) }
