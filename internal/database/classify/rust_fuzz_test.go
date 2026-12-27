//go:build rustoracle

package classify

import (
	"bufio"
	"context"
	"encoding/binary"
	"encoding/json"
	"flag"
	"fmt"
	"io"
	"os"
	"os/exec"
	"reflect"
	"strings"
	"sync"
	"testing"
	"unicode/utf8"
)

// The oracle is the built example core/crates/sqlclassify/examples/oracle.rs. The
// build tag keeps this test out of the gates, which need no cargo for it:
//
//	go test -tags rustoracle -run '^$' -fuzz FuzzRustParity -oracle PATH ./internal/database/classify
var _ = flag.String("oracle", "", "the built Rust classifier oracle")

type rustOracle struct {
	in  io.Writer
	out *bufio.Reader
}

func startOracle(path string) (*rustOracle, error) {
	// The process ends when this one closes its input; a fuzz worker has no
	// later place to stop it.
	cmd := exec.CommandContext(context.Background(), path)
	in, err := cmd.StdinPipe()
	if err != nil {
		return nil, fmt.Errorf("oracle input: %w", err)
	}
	out, err := cmd.StdoutPipe()
	if err != nil {
		return nil, fmt.Errorf("oracle output: %w", err)
	}
	cmd.Stderr = os.Stderr
	if err := cmd.Start(); err != nil {
		return nil, fmt.Errorf("start the oracle: %w", err)
	}
	return &rustOracle{in: in, out: bufio.NewReader(out)}, nil
}

func (o *rustOracle) read(sql string, d Dialect) (portReading, error) {
	head := binary.LittleEndian.AppendUint32([]byte{byte(d)}, uint32(len(sql)))
	var r portReading
	if _, err := o.in.Write(append(head, sql...)); err != nil {
		return r, fmt.Errorf("ask the oracle: %w", err)
	}
	line, err := o.out.ReadBytes('\n')
	if err != nil {
		return r, fmt.Errorf("read the oracle: %w", err)
	}
	if err := json.Unmarshal(line, &r); err != nil {
		return r, fmt.Errorf("decode the answer: %w", err)
	}
	return r, nil
}

// sameReading compares as the vectors do: an absent list and an empty one are one.
func sameReading(a, b portReading) bool {
	if len(a.Statements) == 0 && len(b.Statements) == 0 {
		a.Statements, b.Statements = nil, nil
	}
	return reflect.DeepEqual(a, b)
}

func FuzzRustParity(f *testing.F) {
	path := flag.Lookup("oracle").Value.String()
	for _, sql := range append(portBuilt(), portRandom(200)...) {
		f.Add(sql)
	}
	var (
		once   sync.Once
		oracle *rustOracle
		failed error
	)
	f.Fuzz(func(t *testing.T, sql string) {
		if path == "" {
			t.Fatal("give the built oracle with -oracle")
		}
		// The port cannot be given invalid UTF-8, and it is stricter on NUL.
		if !utf8.ValidString(sql) || strings.ContainsRune(sql, 0) || len(sql) > 1<<16 {
			return
		}
		once.Do(func() { oracle, failed = startOracle(path) })
		if failed != nil {
			t.Fatalf("start the oracle: %v", failed)
		}
		for _, d := range []Dialect{Postgres, MySQL} {
			want := portRead(sql, d)
			got, err := oracle.read(sql, d)
			if err != nil {
				t.Fatalf("ask the oracle about %q: %v", sql, err)
			}
			// The port also withholds an unproven statement whose text looks
			// like a secret, which this package keeps.
			if got.Redacted != nil && strings.Contains(*got.Redacted, "statement withheld") {
				want.Redacted, got.Redacted = nil, nil
			}
			if !sameReading(want, got) {
				t.Fatalf("dialect %d reads %q differently\n go   %s\n rust %s", d, sql, readingText(t, want), readingText(t, got))
			}
		}
	})
}

func readingText(t *testing.T, r portReading) string {
	t.Helper()
	out, err := json.Marshal(r)
	if err != nil {
		t.Fatalf("encode a reading: %v", err)
	}
	return string(out)
}
