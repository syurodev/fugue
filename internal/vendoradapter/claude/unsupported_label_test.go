package claude

import (
	"testing"

	"github.com/syurodev/fugue/internal/vendor"
)

func TestUnsupportedNoticeCarriesTypeAndSubtypeLabel(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct{ line, want string }{
		{`{"type":"system","subtype":"permission_check_status","status":"checking"}`, "system/permission_check_status"},
		{`{"type":"brand_new_type","x":1}`, "brand_new_type"},
	} {
		n := NewNormalizer("s")
		n.BeginTurn("t1")
		obs := feed(t, n, tc.line)
		got, ok := vendor.UnsupportedNoticeLabel(obs.Records)
		if !ok || got != tc.want {
			t.Errorf("label for %s = (%q,%v), want %q", tc.line, got, ok, tc.want)
		}
	}
}
