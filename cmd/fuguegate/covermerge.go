package main

import (
	"bufio"
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
)

// ErrCoverMerge reports profiles that cannot be merged.
var ErrCoverMerge = errors.New("cover profile merge failed")

// runCoverMerge merges the cover profiles the CI test shards upload into one
// profile for `fuguegate coverage`: a block that appears in several profiles
// (internal/app is split over three shards by test name) is written once with
// the sum of its counts, so a statement is covered when any shard ran it and
// is counted once. Every profile must use the same cover mode.
func runCoverMerge(_ context.Context, args []string, stdout io.Writer) error {
	fs := newFlags("covermerge")
	out := fs.String("out", "cover.out", "merged profile to write")
	expect := fs.Int("expect", 0, "number of profiles required (0: any); the CI shard count")
	if err := fs.Parse(args); err != nil {
		return fmt.Errorf("%w: %w", ErrUsage, err)
	}
	if fs.NArg() == 0 {
		return fmt.Errorf("%w: covermerge needs at least one profile", ErrUsage)
	}
	if *expect > 0 && fs.NArg() != *expect {
		return fmt.Errorf("%w: got %d profiles, want %d (a shard did not upload one)", ErrCoverMerge, fs.NArg(), *expect)
	}
	mode := ""
	counts := map[string]int{}
	for _, name := range fs.Args() {
		m, err := mergeProfile(name, counts)
		if err != nil {
			return err
		}
		if mode != "" && m != mode {
			return fmt.Errorf("%w: %s uses mode %q, others use %q", ErrCoverMerge, name, m, mode)
		}
		mode = m
	}
	if err := writeMerged(*out, mode, counts); err != nil {
		return err
	}
	return say(stdout, "covermerge ok: %d profiles, %d blocks", fs.NArg(), len(counts))
}

// mergeProfile adds the blocks of one profile to counts and returns its mode.
// A block is its position and statement count; its value is the hit count.
func mergeProfile(name string, counts map[string]int) (string, error) {
	f, err := os.Open(filepath.Clean(name))
	if err != nil {
		return "", fmt.Errorf("open profile: %w", err)
	}
	mode, readErr := addBlocks(f, name, counts)
	if closeErr := f.Close(); readErr == nil && closeErr != nil {
		return "", fmt.Errorf("close profile: %w", closeErr)
	}
	return mode, readErr
}

func addBlocks(r io.Reader, name string, counts map[string]int) (string, error) {
	sc := bufio.NewScanner(r)
	mode := ""
	for sc.Scan() {
		line := sc.Text()
		if line == "" {
			continue
		}
		if m, ok := strings.CutPrefix(line, "mode: "); ok {
			mode = m
			continue
		}
		cut := strings.LastIndexByte(line, ' ')
		if cut < 0 {
			return "", fmt.Errorf("%w: %s: %q", ErrProfileSyntax, name, line)
		}
		hits, err := strconv.Atoi(line[cut+1:])
		if err != nil || !strings.Contains(line[:cut], ":") || len(strings.Fields(line)) != profileFields {
			return "", fmt.Errorf("%w: %s: %q", ErrProfileSyntax, name, line)
		}
		counts[line[:cut]] += hits
	}
	if err := sc.Err(); err != nil {
		return "", fmt.Errorf("read profile: %w", err)
	}
	if mode == "" {
		return "", fmt.Errorf("%w: %s has no mode line", ErrProfileSyntax, name)
	}
	return mode, nil
}

func writeMerged(name, mode string, counts map[string]int) error {
	keys := make([]string, 0, len(counts))
	for k := range counts {
		keys = append(keys, k)
	}
	slices.Sort(keys)
	var b strings.Builder
	b.WriteString("mode: " + mode + "\n")
	for _, k := range keys {
		b.WriteString(k + " " + strconv.Itoa(counts[k]) + "\n")
	}
	if err := os.WriteFile(filepath.Clean(name), []byte(b.String()), 0o600); err != nil {
		return fmt.Errorf("write merged profile: %w", err)
	}
	return nil
}
