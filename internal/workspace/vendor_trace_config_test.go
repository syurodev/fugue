package workspace

import (
	"path/filepath"
	"testing"
)

func TestHostVendorTraceConfigDefaultAndProvenance(t *testing.T) {
	t.Parallel()
	home := t.TempDir()
	base := DefaultConfig(home, "")
	if base.Host.VendorTrace {
		t.Fatal("default Host.VendorTrace = true, want false")
	}

	raw := "[host]\nvendor_trace = true\n"
	cfg, err := decodeTier2TOML(filepath.Join(home, "config.toml"), []byte(raw), home)
	if err != nil {
		t.Fatalf("decodeTier2TOML: %v", err)
	}
	eff := mergeConfigs(&base, &cfg, nil, nil, home)
	if !eff.Host.VendorTrace {
		t.Fatal("merged Host.VendorTrace = false, want true")
	}
	if eff.Provenance["host.vendor_trace"] != TierGlobal {
		t.Fatalf("provenance[host.vendor_trace] = %v, want %v", eff.Provenance["host.vendor_trace"], TierGlobal)
	}
}
