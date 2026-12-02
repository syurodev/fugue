package claude

// The probe reads and reports the CLI version for display and logs only. No
// version range gates the CLI or warns about it (VR-08): installed and signed
// in are the only facts the probe decides on. The conformance fixtures were
// recorded from claude 2.1.319 and 2.1.331 (vendor-runtime §5) and stay as test
// evidence, not as a runtime check.

import "github.com/syurodev/fugue/internal/vendor"

// Version is the numeric part of a Claude Code version.
type Version = vendor.Version

// ParseVersion reads the numeric version out of strings like
// "2.1.319 (Claude Code)" or a bare "2.1.319-beta.1".
func ParseVersion(s string) (Version, bool) {
	return vendor.ParseVersion(s)
}
