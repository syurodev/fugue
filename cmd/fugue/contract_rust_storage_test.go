package main

import (
	"bufio"
	"errors"
	"io"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/config"
	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/storage"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/workspacememory"
)

// The tests below run the Go store and the Rust store (FUG-603) on one data
// directory, through the storage_probe example of core/crates/storage.

func buildStorageProbe(t *testing.T) string {
	t.Helper()
	return testutil.BuildCoreExample(t, filepath.Join("..", "..", "core"), "fugue-storage", "storage_probe", false)
}

func probeCommand(t *testing.T, bin, dataDir string, args ...string) *exec.Cmd {
	t.Helper()
	cmd := exec.CommandContext(t.Context(), bin)
	cmd.Args = append(append(cmd.Args, dataDir), args...)
	return cmd
}

// probeOnce runs the probe on dataDir to its end.
func probeOnce(t *testing.T, bin, dataDir string) (string, error) {
	t.Helper()
	cmd := probeCommand(t, bin, dataDir)
	type result struct {
		out []byte
		err error
	}
	got := probeAwait(t, func() result {
		out, err := cmd.CombinedOutput()
		return result{out, err}
	})
	return string(got.out), got.err
}

type storageProbe struct {
	cmd *exec.Cmd
	// wait reaps the probe once; a later call returns the first result.
	wait   func() error
	stdin  io.WriteCloser
	stdout *bufio.Reader
	stderr strings.Builder
}

// startStorageProbe starts a probe of the core on dataDir; args follow it.
func startStorageProbe(t *testing.T, bin, dataDir string, args ...string) *storageProbe {
	t.Helper()
	p := &storageProbe{cmd: probeCommand(t, bin, dataDir, args...)}
	stdin, err := p.cmd.StdinPipe()
	if err != nil {
		t.Fatalf("StdinPipe: %v", err)
	}
	stdout, err := p.cmd.StdoutPipe()
	if err != nil {
		t.Fatalf("StdoutPipe: %v", err)
	}
	p.stdin, p.stdout, p.cmd.Stderr = stdin, bufio.NewReader(stdout), &p.stderr
	if err := p.cmd.Start(); err != nil {
		t.Fatalf("start storage_probe: %v", err)
	}
	p.wait = sync.OnceValue(p.cmd.Wait)
	// t.Context is done before cleanups run, so a probe left running is killed; reap it.
	t.Cleanup(func() {
		if err := p.wait(); err != nil {
			t.Logf("storage_probe at cleanup: %v", err)
		}
	})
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
		t.Fatalf("storage_probe ended: %v, %v: %s", got.err, probeAwait(t, p.wait), p.stderr.String())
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
	if err := probeAwait(t, p.wait); err != nil {
		t.Fatalf("storage_probe: %v: %s", err, p.stderr.String())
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
	rows, err := store.DB().QueryContext(t.Context(), query)
	if err != nil {
		t.Fatalf("query: %v", err)
	}
	var out []string
	for rows.Next() {
		var value string
		if err := rows.Scan(&value); err != nil {
			t.Fatalf("scan: %v", err)
		}
		out = append(out, value)
	}
	if err := errors.Join(rows.Err(), rows.Close()); err != nil {
		t.Fatalf("rows: %v", err)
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

func TestRustStorageCreatesTheSchemaTheGoHostCreates(t *testing.T) {
	t.Parallel()
	bin := buildStorageProbe(t)
	rustDir, goDir := filepath.Join(t.TempDir(), "Fugue"), filepath.Join(t.TempDir(), "Fugue")

	probe := startStorageProbe(t, bin, rustDir)
	probe.generation(t, 1)
	probe.run(t, "put from-rust persimmon")
	assertMigrationRows(t, probe.run(t, "migrations"))
	probe.close(t)
	for path, want := range map[string]fs.FileMode{rustDir: 0o700, storage.DBPath(rustDir): 0o600, storage.LockPath(rustDir): 0o600} {
		info, err := os.Stat(path)
		if err != nil || info.Mode().Perm() != want {
			t.Fatalf("%s: mode %v (%v), want %o", path, info, err, want)
		}
	}

	fromRust, fromGo := openGoStore(t, rustDir), openGoStore(t, goDir)
	const schema = "SELECT type || ' ' || name || ' ' || COALESCE(sql, '') FROM sqlite_master ORDER BY type, name"
	if got, want := queryStrings(t, fromRust, schema), queryStrings(t, fromGo, schema); !slices.Equal(got, want) {
		t.Fatalf("schema:\nRust: %v\nGo:   %v", got, want)
	}
	if got := findGoEntries(t, fromRust, "persimmon"); !slices.Equal(got, []string{"from-rust"}) {
		t.Fatalf("Go found %v, want the Rust entry", got)
	}
	assertHealthy(t, fromRust)
}

func TestRustStorageAndTheGoHostExcludeEachOther(t *testing.T) {
	t.Parallel()
	bin, dataDir := buildStorageProbe(t), filepath.Join(t.TempDir(), "Fugue")

	held := openGoStore(t, dataDir)
	out, err := probeOnce(t, bin, dataDir)
	if err == nil || !strings.Contains(out, "already locked") {
		t.Fatalf("storage_probe beside the Go host = %v: %s", err, out)
	}
	closeGoStore(t, held)

	probe := startStorageProbe(t, bin, dataDir)
	probe.generation(t, 2)
	if _, lockErr := storage.AcquireLock(dataDir); !errors.Is(lockErr, storage.ErrDataDirLocked) {
		t.Fatalf("AcquireLock beside the Rust store = %v, want %v", lockErr, storage.ErrDataDirLocked)
	}
	// A crash releases the lock.
	if err := probe.cmd.Process.Kill(); err != nil {
		t.Fatalf("kill storage_probe: %v", err)
	}
	if err := probeAwait(t, probe.wait); err == nil {
		t.Fatal("a killed storage_probe exited cleanly")
	}
	if got := openGoStore(t, dataDir).Incarnation().LockGeneration; got != 3 {
		t.Fatalf("Go LockGeneration after the crash = %d, want 3", got)
	}
}

func TestRustStorageRefusesASchemaNewerThanItsOwn(t *testing.T) {
	t.Parallel()
	bin, dataDir := buildStorageProbe(t), filepath.Join(t.TempDir(), "Fugue")

	first := openGoStore(t, dataDir)
	newer, err := storage.Migrations()
	if err != nil {
		t.Fatalf("Migrations: %v", err)
	}
	newer = append(newer, storage.Migration{Version: len(newer) + 1, Name: "future", SQL: "SELECT 'future';"})
	if err = storage.RunMigrations(t.Context(), first.DB(), clock.NewFake(time.Unix(0, 0)), newer); err != nil {
		t.Fatalf("apply a future migration: %v", err)
	}
	closeGoStore(t, first)

	out, err := probeOnce(t, bin, dataDir)
	if err == nil || !strings.Contains(out, "failed_precondition") || !strings.Contains(out, "schema is not supported") {
		t.Fatalf("storage_probe on a newer schema = %v: %s", err, out)
	}
	db, err := storage.OpenDataDir(t.Context(), dataDir)
	if err != nil {
		t.Fatalf("OpenDataDir: %v", err)
	}
	t.Cleanup(func() {
		if closeErr := db.Close(); closeErr != nil {
			t.Errorf("close: %v", closeErr)
		}
	})
	incarnation, err := storage.CurrentHostIncarnation(t.Context(), db)
	if err != nil || incarnation.LockGeneration != 1 {
		t.Fatalf("incarnation after the refused open = %+v, %v; want generation 1", incarnation, err)
	}
}
