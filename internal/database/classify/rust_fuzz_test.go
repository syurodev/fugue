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
	"slices"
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

// laxer says what the port lets through that this package holds back. The port
// may be stricter: it takes every way the server could read a text.
func laxer(sql string, want, got portReading) string {
	if want.Denied != "" && got.Denied == "" {
		return "a denied name passes"
	}
	if len(want.Statements) == len(got.Statements) {
		for i, w := range want.Statements {
			if weaker(w, got.Statements[i]) {
				return "a statement is read more freely"
			}
		}
	} else if slices.ContainsFunc(want.Statements, notRead) && slices.ContainsFunc(got.Statements, isRead) {
		return "other statements, one of them a read"
	}
	if !keepsNoMore(kept(sql, got), kept(sql, want)) {
		return "more is kept in the history"
	}
	return ""
}

// hidden are the placeholders of both redactions.
var hidden = strings.NewReplacer(redactedStatement, "\x00", "/* «redacted» */", "\x00", redactedLiteral, "\x00")

// keepsNoMore says everything the port's history keeps, piece by piece and in
// order, the one of this package keeps too.
func keepsNoMore(port, own string) bool {
	rest := hidden.Replace(own)
	for _, piece := range strings.Split(hidden.Replace(port), "\x00") {
		at := strings.Index(rest, piece)
		if at < 0 {
			return false
		}
		rest = rest[at+len(piece):]
	}
	return true
}

func isRead(s portStatement) bool  { return s.Kind == Read }
func notRead(s portStatement) bool { return s.Kind != Read }

func weaker(want, got portStatement) bool {
	return (notRead(want) && isRead(got)) || (want.Mutates && !got.Mutates) || (want.Alters && !got.Alters) ||
		(want.NoWhere && !got.NoWhere && got.Kind != Unknown)
}

// kept is what the history would store.
func kept(sql string, r portReading) string {
	if r.Redacted != nil {
		return *r.Redacted
	}
	return sql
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
			if how := laxer(sql, want, got); how != "" {
				t.Fatalf("dialect %d of %q: %s\n go   %s\n rust %s", d, sql, how, readingText(t, want), readingText(t, got))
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
