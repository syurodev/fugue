//go:build unix

package process

import (
	"bytes"
	"encoding/json"
	"errors"
	"flag"
	"os"
	"testing"
)

// parityFile is read by the Rust port (core/crates/process). Every expected
// value in it is what this package does.
const parityFile = "../../core/crates/process/testdata/parity.json"

type statVector struct {
	Line string `json:"line"`
	// Result is "ok", "not_live" or "malformed".
	Result string `json:"result"`
	PID    int    `json:"pid"`
	PPID   int    `json:"ppid"`
	PGID   int    `json:"pgid"`
	Token  string `json:"token"`
}

// textVector is an input and what a parser makes of it; OK false means refused.
type textVector struct {
	Input  string `json:"input"`
	Output string `json:"output"`
	OK     bool   `json:"ok"`
}

type envVector struct {
	Base   []string          `json:"base"`
	Homes  map[string]string `json:"homes"`
	Extras []string          `json:"extras"`
	Result []string          `json:"result"`
}

type proofVector struct {
	Status    StopProofStatus `json:"status"`
	Reason    string          `json:"reason"`
	Confirmed bool            `json:"confirmed"`
}

type parityVectors struct {
	Stat        []statVector  `json:"stat"`
	UserManager []textVector  `json:"user_manager"`
	ScopePath   []textVector  `json:"scope_path"`
	Events      []textVector  `json:"events"`
	Procs       []textVector  `json:"procs"`
	UnitName    []textVector  `json:"unit_name"`
	ValidUnit   []textVector  `json:"valid_unit"`
	BootID      []textVector  `json:"boot_id"`
	SystemdArgs []string      `json:"systemd_args"`
	Env         []envVector   `json:"env"`
	Proofs      []proofVector `json:"proofs"`
}

func statParity() []statVector {
	const tail = " 0 -1 4194304 100 0 0 0 1 1 0 0 20 0 1 0 98765 1000 100"
	lines := []string{
		"42 (vendor) S 1 42 42" + tail,
		"42 (a) b (c) R 7 8 8" + tail,
		"42 (x\ny) D 0 8 8" + tail,
		"42 (vendor) Z 1 42 42" + tail,
		"42 (vendor) Z 1 42 42 0 -1 4194304 100 0 0 0 1 1 0 0 20 0 3 0 98765 1000 100",
		"42 (vendor) X 1 42 42" + tail,
		// A process being removed: no thread left, no group.
		"42 (vendor) Z 0 -1 -1 0 -1 4 0 0 0 0 0 0 0 0 20 0 0 0 98765 0 0",
		"42 (vendor) X 0 -1 -1 0 -1 4 0 0 0 0 0 0 0 0 20 0 0 0 98765 0 0",
		"42 (vendor) S 1 42 42 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 0 0",
		"42 (vendor) S -1 42 42" + tail,
		"42 (vendor) S 1 42 42",
		"0 (vendor) S 1 42 42" + tail,
		"(vendor) S 1 42 42" + tail,
		"42 vendor S 1 42 42" + tail,
		"42 (vendor)",
		"",
	}
	out := make([]statVector, len(lines))
	for i, line := range lines {
		v := statVector{Line: line, Result: "ok"}
		entry, err := parseProcStat(line, " boot\n")
		switch {
		case errors.Is(err, errProcNotLive):
			v.Result = "not_live"
		case err != nil:
			v.Result = "malformed"
		default:
			v.PID, v.PPID, v.PGID, v.Token = entry.pid, entry.ppid, entry.pgid, entry.startToken
		}
		out[i] = v
	}
	return out
}

func textParity(inputs []string, f func(string) (string, bool)) []textVector {
	out := make([]textVector, len(inputs))
	for i, in := range inputs {
		got, ok := f(in)
		if !ok {
			got = ""
		}
		out[i] = textVector{Input: in, Output: got, OK: ok}
	}
	return out
}

func boolParity(inputs []string, f func(string) bool) []textVector {
	return textParity(inputs, func(in string) (string, bool) { return "", f(in) })
}

func envParity() []envVector {
	vectors := []envVector{
		{Base: []string{"PATH=/usr/bin", "HOME=/h", "USER=a", "LOGNAME=a", "LANG=en", "TERM=xterm", "SECRET=x", "NOEQUALS"}},
		{
			Base:   []string{"PATH=/a", "PATH=/b", "LANG=a=b"},
			Homes:  map[string]string{"CLAUDE_CONFIG_DIR": "/c", "CODEX_HOME": "", "": "x"},
			Extras: []string{"LANG=C", "TERM=vt100", "EMPTY=", "=x", "BARE"},
		},
	}
	for i := range vectors {
		v := &vectors[i]
		v.Result = FilterEnv(v.Base, DefaultAllowlist(), v.Homes, v.Extras)
	}
	return vectors
}

func proofParity() []proofVector {
	reasons := []string{
		ReasonCgroupEmpty, ReasonProcessUnreadable, ReasonScopeRemoved, ReasonBootChanged, ReasonScopeUnavailable,
		ReasonScopeUnverified, ReasonGroupEmpty, ReasonGroupNotEmpty, ReasonContextCanceled, ReasonInterruptFailed,
		ReasonKillFailed, ReasonPipeHeldOpen, ReasonIdentityMismatch,
	}
	statuses := []StopProofStatus{StopProofProved, StopProofUnknown}
	out := make([]proofVector, 0, len(statuses)*len(reasons))
	for _, status := range statuses {
		for _, reason := range reasons {
			confirmed := TreeConfirmedGone(StopProof{Status: status, Reason: reason})
			out = append(out, proofVector{Status: status, Reason: reason, Confirmed: confirmed})
		}
	}
	return out
}

func generateProcessParity(t *testing.T) []byte {
	t.Helper()
	const unit = "fugue-vendor-s1.scope"
	manager := []string{
		"0::/user.slice/user-1000.slice/user@1000.service/app.slice/x.scope\n",
		"1:name=systemd:/\n0::/user.slice/user-1000.slice/session-1.scope\n",
		"0::/system.slice/ssh.service\n",
		"0::/\n",
		"0::/a/../user@1000.service\n",
		"1:cpu:/\n",
		"",
	}
	paths := []string{
		"0::/user.slice/app.slice/" + unit + "\n",
		"0::/" + unit + "/\n",
		"0::/user.slice/x" + unit + "\n",
		"0::/user.slice/" + unit + "/nested\n",
		"1:x:/" + unit + "\n",
		"  0::/a/" + unit + "  \n",
		"",
	}
	encoded, err := json.MarshalIndent(parityVectors{
		Stat: statParity(),
		UserManager: textParity(manager, func(in string) (string, bool) {
			return extractUserManagerCgroupRel(in, 1000)
		}),
		ScopePath: textParity(paths, func(in string) (string, bool) { return parseProcCgroupRelPath(in, unit) }),
		Events: boolParity(
			[]string{"populated 0\nfrozen 0\n", "populated 1\nfrozen 0\n", "  populated   0  ", "populated 00", ""},
			isCgroupEventsUnpopulated),
		Procs: textParity([]string{"1\n2\n\n 3 \n", "", "0\n", "-1\n", "1\nx\n"}, func(in string) (string, bool) {
			pids, ok := parseCgroupProcs(in)
			text, err := json.Marshal(append([]int{}, pids...))
			return string(text), ok && err == nil
		}),
		UnitName: textParity(
			[]string{"abc-DEF_012", " s 1 ", "a/b..c", "sess-é中", "---", "_", "", "   "},
			func(in string) (string, bool) {
				name, err := buildScopeUnitName(in)
				return name, err == nil
			}),
		ValidUnit: boolParity([]string{
			unit, "fugue-vendor-.scope", "other-s1.scope", "fugue-vendor-s1.service",
			"fugue-vendor-a/b.scope", "fugue-vendor-a..b.scope",
		}, isValidScopeUnit),
		BootID: textParity([]string{
			"boot:5", "boot:05", "boot:0", "boot:", ":5", "boot", "bo ot:5", "boot:5 ", "boot:+5", "boot:5:6",
			"boot:18446744073709551615", "boot:18446744073709551616",
		}, linuxTokenBootID),
		SystemdArgs: buildSystemdRunArgs("/usr/bin/systemd-run", unit, "2G", 100, []string{"claude", "--print"}),
		Env:         envParity(),
		Proofs:      proofParity(),
	}, "", " ")
	if err != nil {
		t.Fatal(err)
	}
	return append(encoded, '\n')
}

// Regenerate with -update; the Go core is frozen, so a difference here means the
// vectors were edited.
func TestParityVectorsForTheRustPortAreCurrent(t *testing.T) {
	t.Parallel()
	got := generateProcessParity(t)
	if f := flag.Lookup("update"); f != nil && f.Value.String() == "true" {
		if err := os.WriteFile(parityFile, got, 0o600); err != nil {
			t.Fatal(err)
		}
	}
	want, err := os.ReadFile(parityFile)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(got, want) {
		t.Fatal("stale vectors, run `go tool task test-pkg PKG='./internal/process/ -update' RUN=ParityVectors`")
	}
}
