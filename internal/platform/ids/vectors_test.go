package ids_test

import (
	"encoding/hex"
	"encoding/json"
	"flag"
	"os"
	"testing"
	"time"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/ids"
)

// vectorFile is read by the Rust port (core/crates/platform). It lives there so a regenerated
// file runs the Rust gates in CI.
const vectorFile = "../../../core/crates/platform/testdata/ids.json"

type uuidVector struct {
	Millis     int64  `json:"millis"`
	ExtraNanos int64  `json:"extra_nanos"`
	Random     string `json:"random"`
	ID         string `json:"id"`
}

type fixedRandom []byte

func (f fixedRandom) Read(p []byte) error {
	copy(p, f)
	return nil
}

func uuidVectors(t *testing.T) []uuidVector {
	t.Helper()
	millis := []int64{0, 1, 255, 256, 1793534400000, 1<<48 - 1, 1<<48 + 5, -1, -1000}
	randoms := []fixedRandom{
		make(fixedRandom, 10),
		{0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff},
		{0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0x10, 0x32},
	}
	out := make([]uuidVector, 0, len(millis)*2*len(randoms))
	for _, ms := range millis {
		for _, extra := range []int64{0, 999_999} {
			for _, random := range randoms {
				at := time.UnixMilli(ms).Add(time.Duration(extra))
				id, err := ids.NewUUIDv7(clock.NewFake(at), random).NewID()
				if err != nil {
					t.Fatal(err)
				}
				out = append(out, uuidVector{Millis: ms, ExtraNanos: extra, Random: hex.EncodeToString(random), ID: id})
			}
		}
	}
	return out
}

func generateVectors(t *testing.T) []byte {
	t.Helper()
	shapes := map[string]bool{}
	for _, in := range []string{
		"019a3f4a-8d00-7abc-8def-0123456789ab", "00000000-0000-0000-0000-000000000000",
		"ffffffff-ffff-ffff-ffff-ffffffffffff", "019A3F4A-8D00-7ABC-8DEF-0123456789AB",
		"019a3f4a8d007abc8def0123456789ab", "019a3f4a-8d00-7abc-8def-0123456789a",
		"019a3f4a-8d00-7abc-8def-0123456789abc", "019a3f4a-8d00-7abc-8def-0123456789ag",
		"019a3f4a_8d00-7abc-8def-0123456789ab", "{019a3f4a-8d00-7abc-8def-0123456789ab}",
		"urn:uuid:019a3f4a-8d00-7abc-8def-0123456789ab", " 019a3f4a-8d00-7abc-8def-0123456789ab",
		"019a3f4a-8d00-7abc-8def-0123456789é", "",
	} {
		shapes[in] = ids.IsUUID(in)
	}
	data, err := json.MarshalIndent(map[string]any{"uuid_v7": uuidVectors(t), "is_uuid": shapes}, "", " ")
	if err != nil {
		t.Fatal(err)
	}
	return append(data, '\n')
}

// Regenerate with -update after a change of the format.
func TestVectorsForTheRustPortAreCurrent(t *testing.T) {
	t.Parallel()
	got := generateVectors(t)
	if f := flag.Lookup("update"); f != nil && f.Value.String() == "true" {
		if err := os.WriteFile(vectorFile, got, 0o600); err != nil {
			t.Fatal(err)
		}
		return
	}
	want, err := os.ReadFile(vectorFile)
	if err != nil {
		t.Fatal(err)
	}
	if diff := cmp.Diff(string(want), string(got)); diff != "" {
		t.Fatalf("stale vectors, run `go tool task test-pkg PKG='./internal/platform/ids/ -update' "+
			"RUN=TestVectorsForTheRustPortAreCurrent` (-file +code):\n%s", diff)
	}
}
