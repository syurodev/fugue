package agy

// The fake `agy -p /usage --output-format json` (this test binary re-execed),
// modelled on agy 1.5.18: a JSON document with the quota groups when signed in,
// the sign-in link and a wait when signed out, and exit 2 for an API-key login.
// The fake reads its stdin to the end first: the runner closes stdin only after
// the spawn has read the process identity, so a fake that exits at once cannot
// race that read.

import (
	"io"
	"os"
	"strconv"
	"strings"
	"syscall"
)

const (
	usageFlag                      = "-p"
	setsidChildArg                 = "setsid-child"
	fakeUsageSignedOutConfigDir    = "/usage/signed-out"
	fakeUsageWaitsConfigDir        = "/usage/signed-out-waits"
	fakeUsageNoQuotaLoginConfigDir = "/usage/api-key"
	fakeUsageMalformedConfigDir    = "/usage/malformed"
	fakeUsageFloodConfigDir        = "/usage/flood"
	fakeUsageHostileConfigDir      = "/usage/hostile"
	fakeUsageNoBucketsConfigDir    = "/usage/no-buckets"
	fakeUsageFailsConfigDir        = "/usage/fails"
	fakeUsageRecordPrefix          = "/usage/record:"
	fakeUsageChildPrefix           = "/usage/child:"

	// The reset times the fake prints.
	usageWeeklyReset   = "2026-12-18T00:00:00Z"
	usageFiveHourReset = "2026-12-12T21:00:00Z"
	// The names the reading gives the first group's two windows.
	windowG1B1 = "g1_b1"
	windowG1B2 = "g1_b2"
	statusOK   = "allowed"
)

// fakeUsageDocument is the documented document. The response text says "0%
// remaining" on purpose: the host must never read it.
const fakeUsageDocument = `{"command":{"name":"usage","data":{"groups":[` +
	`{"name":"Gemini Models","buckets":[` +
	`{"id":"weekly","window":"weekly","remaining_fraction":0.62,"reset_time":"` + usageWeeklyReset + `"},` +
	`{"id":"five_hour","window":"5h","remaining_fraction":0.15,"reset_time":"` + usageFiveHourReset + `"}]},` +
	`{"name":"Claude and GPT models","buckets":[` +
	`{"id":"weekly","window":"weekly","remaining_fraction":0.9,"reset_time":"` + usageWeeklyReset + `"},` +
	`{"id":"five_hour","window":"5h","remaining_fraction":0,"reset_time":"` + usageFiveHourReset + `"}]}` +
	`]}},"response":"Gemini Models 0% remaining. Claude and GPT models 100% remaining.","total_tokens":0}` + "\n"

func runFakeAgyUsage() int {
	if _, err := io.Copy(io.Discard, os.Stdin); err != nil {
		return 3
	}
	if strings.Join(os.Args[1:], " ") != "-p /usage --output-format json" ||
		envHasPrefix("FUGUE_VAULT_KEY=") || envHasPrefix("FUGUE_TEST_OUTER_SECRET=") || !envHasPrefix("TERM=dumb") {
		writeOut("bad-probe\n")
		return 3
	}
	home := agyHomeEnv()
	if path, ok := strings.CutPrefix(home, fakeUsageRecordPrefix); ok {
		if code := recordFakeModelsCall(fakeModelsRecordPrefix + path); code != 0 {
			return code
		}
		writeOut(fakeUsageDocument)
		return 0
	}
	if path, ok := strings.CutPrefix(home, fakeUsageChildPrefix); ok {
		spawnGroupChild(path)
		hangForever()
		return 0
	}
	return fakeUsageByHome(home)
}

func fakeUsageByHome(home string) int {
	switch home {
	case fakeUsageSignedOutConfigDir:
		writeOut("Sign in to continue: https://accounts.example.invalid/o/oauth2/auth?state=SECRET\n")
		return 1
	case fakeUsageWaitsConfigDir:
		writeOut("Sign in to continue: https://accounts.example.invalid/o/oauth2/auth?state=SECRET\n")
		hangForever()
		return 0
	case fakeUsageNoQuotaLoginConfigDir:
		if _, err := os.Stderr.WriteString("Error: quota is not available for API-key logins\n"); err != nil {
			return 3
		}
		return usageNoQuotaExit
	case fakeUsageMalformedConfigDir:
		writeOut(`{"command":{"data":{"groups":[{"name":"Gemini` + "\n")
		return 0
	case fakeUsageFloodConfigDir:
		floodOut()
		return 0
	case fakeUsageHostileConfigDir:
		writeOut(hostileUsageDocument())
		return 0
	case fakeUsageNoBucketsConfigDir:
		writeOut(`{"command":{"data":{"groups":[{"name":"Gemini Models","buckets":[{"id":"weekly"}]}]}}}` + "\n")
		return 0
	case fakeUsageFailsConfigDir:
		return 1
	}
	writeOut(fakeUsageDocument)
	return 0
}

// hostileUsageDocument is a document a hostile CLI could print: control and
// bidi characters and a huge name in the group, more groups and buckets than
// any account has, and out-of-range fractions.
func hostileUsageDocument() string {
	var b strings.Builder
	b.WriteString(`{"command":{"data":{"groups":[`)
	for g := range 9 {
		if g > 0 {
			b.WriteByte(',')
		}
		name := "Group-" + strconv.Itoa(g)
		if g == 0 {
			name = `Evil\u202e\u001b[2J\u200b ` + strings.Repeat("x", 4000)
		}
		b.WriteString(`{"name":"` + name + `","buckets":[`)
		for k := range 9 {
			if k > 0 {
				b.WriteByte(',')
			}
			fraction := "7.5"
			if k%2 == 1 {
				fraction = "-3"
			}
			b.WriteString(`{"window":"Window ` + strconv.Itoa(k) + `","remaining_fraction":` + fraction + `,"reset_time":"` + usageFiveHourReset + `"}`)
		}
		b.WriteString(`]}`)
	}
	b.WriteString(`]}}}` + "\n")
	return b.String()
}

// spawnGroupChild starts a child in the fake's own process group, which is what
// a real CLI's helper process is, and records its pid.
func spawnGroupChild(pidFile string) {
	exe, err := os.Executable()
	if err != nil {
		os.Exit(1)
	}
	// No files: the child must not hold the fake's stdout open.
	child, err := os.StartProcess(exe, []string{exe, setsidChildArg}, &os.ProcAttr{Files: []*os.File{nil, nil, nil}})
	if err != nil {
		os.Exit(1)
	}
	if err := os.WriteFile(pidFile, []byte(strconv.Itoa(child.Pid)), 0o600); err != nil {
		os.Exit(1)
	}
}

// processGone reports whether pid no longer runs; a zombie that waits for
// init to reap it counts as gone.
func processGone(pid int) bool {
	if syscall.Kill(pid, 0) != nil {
		return true
	}
	raw, err := os.ReadFile("/proc/" + strconv.Itoa(pid) + "/stat")
	if err != nil {
		return true
	}
	_, after, found := strings.Cut(string(raw), ") ")
	return found && strings.HasPrefix(after, "Z")
}
