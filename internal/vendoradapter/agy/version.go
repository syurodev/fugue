package agy

// The probe reads and reports the CLI version for display and logs only. No
// version range gates the CLI or warns about it (VR-08). The ACP behavior
// (handshake, session, prompt, tool calls and the nested
// `session/request_permission` outcome) was measured on agy 1.5.9 and 1.5.10
// (vendor-runtime §5.3, §11); that stays as test evidence, not as a runtime
// check. The status commands were measured later: `agy models` for the login
// state on 1.5.18, `-p /usage --output-format json` for the quota on 1.5.18
// (2026-11-30; usage.go) and the model listing on 1.5.14.

import "github.com/syurodev/fugue/internal/vendor"

// Version is the numeric part of an Antigravity CLI version.
type Version = vendor.Version

// ParseVersion reads the numeric version out of strings like "1.5.9" or
// "agy 1.5.9".
func ParseVersion(s string) (Version, bool) {
	return vendor.ParseVersion(s)
}
