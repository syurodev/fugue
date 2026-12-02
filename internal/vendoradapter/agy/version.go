package agy

// The probe reads and reports the CLI version for display and logs only. No
// version range gates the CLI or warns about it (VR-08). The ACP behavior
// (handshake, session, prompt, tool calls and the nested
// `session/request_permission` outcome) was measured on agy 1.5.9 and 1.5.10
// (vendor-runtime §5.3, §11); that stays as test evidence, not as a runtime
// check.

import "github.com/syurodev/fugue/internal/vendor"

// Version is the numeric part of an Antigravity CLI version.
type Version = vendor.Version

// ParseVersion reads the numeric version out of strings like "1.5.9" or
// "agy 1.5.9".
func ParseVersion(s string) (Version, bool) {
	return vendor.ParseVersion(s)
}
