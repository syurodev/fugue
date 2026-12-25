package imagehdr

import (
	"flag"
	"testing"

	"go.uber.org/goleak"
)

func TestMain(m *testing.M) {
	flag.Bool("update", false, "rewrite the vectors the Rust port reads")
	goleak.VerifyTestMain(m)
}
