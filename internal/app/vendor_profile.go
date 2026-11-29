package app

// The client-selectable session profile validation: every value reuses the
// vetted adapter argv allowlist, so a value that would not reach argv or RPC
// never reaches spawn either. The value is never echoed back.

import (
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendoradapter/agy"
	"github.com/syurodev/fugue/internal/vendoradapter/claude"
	"github.com/syurodev/fugue/internal/vendoradapter/codex"
)

// validateVendorProfile validates against the Claude allowlist, the default
// vendor of callers that do not name one.
func validateVendorProfile(profile VendorProfile) error {
	return validateVendorProfileFor(VendorClaude, profile)
}

// validateVendorProfileFor validates the profile against the named vendor's
// own argv allowlist.
func validateVendorProfileFor(vendorName string, profile VendorProfile) error {
	spec := &vendor.StartSpec{Model: profile.Model, Effort: profile.Effort, ResumeSessionID: profile.ResumeSessionID}
	switch vendorName {
	case VendorCodex:
		if _, err := codex.BuildArgv(codex.DefaultBinary, spec); err != nil {
			return errcode.New(errcode.VendorInvalidProfile, "a session profile value is not allowed")
		}
		return nil
	case VendorAGY:
		if _, err := agy.BuildArgv(agy.DefaultBinary, spec); err != nil {
			return errcode.New(errcode.VendorInvalidProfile, "a session profile value is not allowed")
		}
		return nil
	default:
		if _, err := claude.BuildArgv(claude.DefaultBinary, spec); err != nil {
			return errcode.New(errcode.VendorInvalidProfile, "a session profile value is not allowed")
		}
		return nil
	}
}
