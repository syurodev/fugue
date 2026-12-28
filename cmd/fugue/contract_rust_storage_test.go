package main

import (
	"bufio"
	"fmt"
	"io"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/config"
	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/storage"
	"github.com/syurodev/fugue/internal/workspacememory"
)

// The tests below run the Go store and the Rust store (FUG-603) on one data
// directory, through the storage_probe example of core/crates/storage.

func buildStorageProbe(t *testing.T) string {
	t.Helper()
	return coreBinary(t, "examples", "storage_probe")
}

func probeCommand(t *testing.T, bin, dataDir string, args ...string) *exec.Cmd {
	t.Helper()
	return procCommand(t, bin, append([]string{dataDir}, args...)...)
}

type storageProbe struct {
	proc   *proc
	stdin  io.WriteCloser
	stdout *bufio.Reader
}

// startStorageProbe starts a probe of the core on dataDir; args follow it.
func startStorageProbe(t *testing.T, bin, dataDir string, args ...string) *storageProbe {
	t.Helper()
	cmd := probeCommand(t, bin, dataDir, args...)
	stdin, err := cmd.StdinPipe()
	if err != nil {
		t.Fatalf("StdinPipe: %v", err)
	}
	stdout, started := pipeStdout(t, cmd)
	p := &storageProbe{proc: startProc(t, cmd), stdin: stdin, stdout: bufio.NewReader(stdout)}
	started()
	return p
}

func (p *storageProbe) line(t *testing.T) string {
	t.Helper()
	type result struct {
		line string
		err  error
	}
	got := probeAwait(t, func() result {
		line, err := p.stdout.ReadString('\n')
		return result{line, err}
	})
	if got.err != nil {
		t.Fatalf("storage_probe ended: %v, %v: %s", got.err, p.proc.wait(t), p.proc.stderr.String())
	}
	return strings.TrimSpace(got.line)
}

func (p *storageProbe) generation(t *testing.T, want uint64) {
	t.Helper()
	if got := p.line(t); got != "generation "+strconv.FormatUint(want, 10) {
		t.Fatalf("storage_probe printed %q, want generation %d", got, want)
	}
}

// run sends one command and returns what it printed before "ok".
func (p *storageProbe) run(t *testing.T, command string) []string {
	t.Helper()
	if _, err := io.WriteString(p.stdin, command+"\n"); err != nil {
		t.Fatalf("send %q: %v", command, err)
	}
	var out []string
	for line := p.line(t); line != "ok"; line = p.line(t) {
		out = append(out, line)
	}
	return out
}

func (p *storageProbe) close(t *testing.T) {
	t.Helper()
	if err := p.stdin.Close(); err != nil {
		t.Fatalf("close stdin: %v", err)
	}
	if err := p.proc.wait(t); err != nil {
		t.Fatalf("storage_probe: %v: %s", err, p.proc.stderr.String())
	}
}

func openGoStore(t *testing.T, dataDir string) *storage.Store {
	t.Helper()
	store, err := storage.OpenStore(t.Context(), config.Config{DataDir: dataDir},
		clock.NewFake(time.Date(2026, 12, 25, 8, 0, 0, 120_000_000, time.UTC)), ids.NewSequence("go"))
	if err != nil {
		t.Fatalf("OpenStore: %v", err)
	}
	t.Cleanup(func() { closeGoStore(t, store) })
	return store
}

func closeGoStore(t *testing.T, store *storage.Store) {
	t.Helper()
	if err := store.Close(); err != nil {
		t.Fatalf("close Go store: %v", err)
	}
}

// noSecrets is the memory store's scanner port; these entries hold no secret.
type noSecrets struct{}

func (noSecrets) Scan(string) []workspacememory.SecretFinding { return nil }

func goMemory(t *testing.T, store *storage.Store) *workspacememory.Store {
	t.Helper()
	memory, err := workspacememory.NewStore(store.DB(), clock.NewFake(time.Date(2026, 12, 25, 9, 0, 0, 0, time.UTC)),
		ids.NewSequence("memory"), noSecrets{}, nil, nil, workspacememory.Config{})
	if err != nil {
		t.Fatalf("workspacememory.NewStore: %v", err)
	}
	return memory
}

func putGoEntry(t *testing.T, store *storage.Store, label, body string) {
	t.Helper()
	if _, err := goMemory(t, store).Add(t.Context(), &workspacememory.AddInput{
		WorkspaceID: "ws", Kind: workspacememory.KindNote, Label: label, Summary: label, Body: body, Author: workspacememory.AuthorUser,
	}); err != nil {
		t.Fatalf("add entry %s: %v", label, err)
	}
}

func findGoEntries(t *testing.T, store *storage.Store, word string) []string {
	t.Helper()
	found, err := goMemory(t, store).Search(t.Context(), &workspacememory.SearchInput{WorkspaceID: "ws", Query: word})
	if err != nil {
		t.Fatalf("search %s: %v", word, err)
	}
	labels := make([]string, 0, len(found.Results))
	for i := range found.Results {
		labels = append(labels, found.Results[i].Label)
	}
	return labels
}

// queryStrings returns the single text column of query.
func queryStrings(t *testing.T, store *storage.Store, query string) []string {
	t.Helper()
	rows := collect(t)(store.DB().QueryContext(t.Context(), query))
	out := make([]string, 0, len(rows))
	for _, row := range rows {
		if len(row) != 1 {
			t.Fatalf("query: %d columns, want 1", len(row))
		}
		for _, value := range row {
			out = append(out, fmt.Sprint(value))
		}
	}
	return out
}

func assertHealthy(t *testing.T, store *storage.Store) {
	t.Helper()
	if got := queryStrings(t, store, "PRAGMA integrity_check"); !slices.Equal(got, []string{"ok"}) {
		t.Fatalf("integrity_check = %v", got)
	}
	if got := queryStrings(t, store, "PRAGMA foreign_key_check"); len(got) != 0 {
		t.Fatalf("foreign_key_check = %v", got)
	}
}

// assertMigrationRows checks what the probe lists against the Go host's own
// migrations, and that each time is written as Go writes it.
func assertMigrationRows(t *testing.T, rows []string) {
	t.Helper()
	known, err := storage.Migrations()
	if err != nil {
		t.Fatalf("Migrations: %v", err)
	}
	if len(rows) != len(known) {
		t.Fatalf("%d applied migrations, the Go host has %d", len(rows), len(known))
	}
	for i, row := range rows {
		fields := strings.Fields(row)
		if len(fields) != 3 || fields[0] != strconv.Itoa(known[i].Version) || fields[1] != known[i].Name {
			t.Fatalf("applied migration %q, want %d %s", row, known[i].Version, known[i].Name)
		}
		if parsed, err := time.Parse(time.RFC3339Nano, fields[2]); err != nil || parsed.Format(time.RFC3339Nano) != fields[2] {
			t.Fatalf("applied_at %q is not as Go writes it (%v)", fields[2], err)
		}
	}
}

func TestRustStorageOpensWhatTheGoHostWrote(t *testing.T) {
	t.Parallel()
	bin, dataDir := buildStorageProbe(t), filepath.Join(t.TempDir(), "Fugue")

	first := openGoStore(t, dataDir)
	putGoEntry(t, first, "from-go", "kumquat")
	closeGoStore(t, first)

	probe := startStorageProbe(t, bin, dataDir)
	probe.generation(t, 2)
	if got := probe.run(t, "find kumquat"); !slices.Equal(got, []string{"found from-go"}) {
		t.Fatalf("Rust found %v, want the Go entry", got)
	}
	probe.run(t, "put from-rust persimmon")
	assertMigrationRows(t, probe.run(t, "migrations"))
	probe.close(t)

	second := openGoStore(t, dataDir)
	if got := second.Incarnation().LockGeneration; got != 3 {
		t.Fatalf("Go LockGeneration = %d, want 3", got)
	}
	if got := findGoEntries(t, second, "persimmon"); !slices.Equal(got, []string{"from-rust"}) {
		t.Fatalf("Go found %v, want the Rust entry", got)
	}
	assertHealthy(t, second)
}
