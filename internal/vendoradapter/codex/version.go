package codex

// The probe reads and reports the CLI version for display and logs only. No
// version range gates the CLI or warns about it (VR-08). F9.7 verified codex
// 0.167.0 (vendor-runtime §5.2, §11); that stays as test evidence, not as a
// runtime check.

import "github.com/syurodev/fugue/internal/vendor"

// Version is the numeric part of a Codex CLI version.
type Version = vendor.Version

// ParseVersion reads the numeric version out of strings like
// "codex-cli 0.167.0" or a bare "0.167.0-beta.1".
func ParseVersion(s string) (Version, bool) {
	return vendor.ParseVersion(s)
}
