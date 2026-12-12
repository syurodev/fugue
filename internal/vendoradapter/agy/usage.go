package agy

// The quota reading (FUG-128): `agy -p /usage --output-format json`, which
// prints the account's quota as one JSON document and makes no model call
// (measured on agy 1.5.18, 2026-11-30). Signed out, the same command starts the
// sign-in flow and waits 60 s, so the host runs it only right after the login
// probe said signed in and runs it as a supervised process under the check
// limit. The host reads `command.data.groups[].buckets[]` and never the
// `response` text. The document is untrusted data: bounded, parsed leniently,
// and its names are sanitized and capped before they reach the account.

import (
	"context"
	"encoding/json"
	"math"
	"regexp"
	"strconv"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

// usageNoQuotaExit is the exit code of `-p /usage` for an API-key login
// (GEMINI_API_KEY): such a login has no account quota.
const usageNoQuotaExit = 2

// Caps on what is read from one document, so a hostile CLI cannot fill the
// account with windows. The registry caps the windows again.
const (
	maxUsageGroups  = 4
	maxUsageBuckets = 4
)

// Window labels for the two buckets agy documents, shared with the other
// vendors' rows ("5h", "7d").
const (
	labelFiveHour = "5h"
	labelWeekly   = "7d"
)

// usageArgs is the quota command; the order matters to agy.
func usageArgs() []string { return []string{"-p", "/usage", "--output-format", "json"} }

// ReadQuota implements vendor.QuotaReader. See the port for when it may run.
func (a *Adapter) ReadQuota(ctx context.Context, home vendor.AccountHome) (vendor.QuotaReading, error) {
	path, err := vendor.ResolveBinary(DefaultBinary, a.Binary)
	if err != nil {
		return vendor.QuotaReading{}, errcode.Wrap(errcode.CodeOf(err), "resolve agy binary", err)
	}
	dir, err := vendor.PrepareListingDir(a.ListingDir)
	if err != nil {
		return vendor.QuotaReading{}, errcode.Wrap(errcode.CodeOf(err), "agy quota directory", err)
	}
	processID, err := vendor.ListingProcessID(a.IDs, a.Clock)
	if err != nil {
		return vendor.QuotaReading{}, errcode.Wrap(errcode.CodeOf(err), "allocate an agy quota process identity", err)
	}
	res, err := vendor.RunSupervised(ctx, &vendor.SupervisedOptions{
		Name:          DefaultBinary,
		Path:          path,
		Args:          usageArgs(),
		Env:           ProbeEnv(a.HostEnv, home),
		Cwd:           dir,
		ProcessID:     processID,
		XDGRuntimeDir: a.XDGRuntimeDir,
		Probe:         a.SystemdProbe,
		Clock:         a.Clock,
		Timeout:       a.ProbeTimeout,
		OutputLimit:   vendor.QuotaOutputLimit,
	})
	if err != nil {
		return vendor.QuotaReading{}, errcode.Wrap(errcode.CodeOf(err), "run agy quota command", err)
	}
	switch {
	case !res.Ran:
		return vendor.QuotaReading{}, nil
	case res.ExitCode == usageNoQuotaExit:
		return vendor.QuotaReading{Known: true, Limit: vendor.RateLimit{Complete: true}}, nil
	case res.ExitCode != 0:
		return vendor.QuotaReading{}, nil
	}
	return parseUsage(res.Stdout), nil
}

// usageDoc is the part of the document the host reads. Every vendor field is
// kept raw and read by the helpers below, so one field of an unexpected type
// costs that field, never the document.
type usageDoc struct {
	Command struct {
		Data struct {
			Groups []map[string]json.RawMessage `json:"groups"`
		} `json:"data"`
	} `json:"command"`
}

// parseUsage reads the buckets of every group into windows. Anything that is
// not the documented document, or that carries no usable bucket, is an unknown
// quota, which includes the sign-in text a signed-out CLI prints.
func parseUsage(stdout string) vendor.QuotaReading {
	var doc usageDoc
	if json.Unmarshal([]byte(stdout), &doc) != nil {
		return vendor.QuotaReading{}
	}
	groups := doc.Command.Data.Groups
	limit := vendor.RateLimit{Complete: true}
	for gi := range min(len(groups), maxUsageGroups) {
		group := vendor.SanitizeQuotaText(firstText(groups[gi], groupNameKeys()), vendor.MaxQuotaGroupRunes)
		if group == "" {
			group = "Group " + strconv.Itoa(gi+1)
		}
		var buckets []map[string]json.RawMessage
		if json.Unmarshal(groups[gi]["buckets"], &buckets) != nil {
			continue
		}
		for bi := range min(len(buckets), maxUsageBuckets) {
			if w, ok := usageWindow(buckets[bi], group, "g"+strconv.Itoa(gi+1)+"_b"+strconv.Itoa(bi+1)); ok {
				limit.Windows = append(limit.Windows, w)
			}
		}
	}
	if len(limit.Windows) == 0 {
		return vendor.QuotaReading{}
	}
	return vendor.QuotaReading{Known: true, Limit: limit}
}

// usageWindow turns one bucket into a window: the share used is one minus the
// remaining fraction. A bucket without a finite remaining fraction, or one the
// CLI marks disabled, says nothing about the quota and is skipped.
func usageWindow(bucket map[string]json.RawMessage, group, name string) (vendor.Window, bool) {
	var remaining float64
	var disabled bool
	if raw, ok := bucket["remaining_fraction"]; !ok || json.Unmarshal(raw, &remaining) != nil || math.IsNaN(remaining) || math.IsInf(remaining, 0) {
		return vendor.Window{}, false
	}
	if raw, ok := bucket["disabled"]; ok && json.Unmarshal(raw, &disabled) == nil && disabled {
		return vendor.Window{}, false
	}
	remaining = min(1, max(0, remaining))
	w := vendor.Window{
		Name:  name,
		Group: group,
		Label: bucketLabel(bucket),
		// Four decimals keep 1-0.15 an exact 0.85 at the gate.
		Utilization: math.Round((1-remaining)*10000) / 10000,
		Status:      "allowed",
	}
	if remaining == 0 {
		w.Status = "rejected"
	}
	var reset string
	if raw, ok := bucket["reset_time"]; ok && json.Unmarshal(raw, &reset) == nil {
		if t, err := time.Parse(time.RFC3339, reset); err == nil {
			w.ResetsAt = t
		}
	}
	return w, true
}

// groupNameKeys and bucketKindKeys list, in order, the fields that may name a
// group and say which window a bucket is. The document does not guarantee one
// spelling, so any of them is read.
func groupNameKeys() []string { return []string{"display_name", "name", "label", "title", "id"} }

func bucketKindKeys() []string {
	return []string{"refresh_window_label", "window_label", "window", "display_name", "name", "label", "bucket_id", "id"}
}

var (
	weeklyPattern   = regexp.MustCompile(`(?i)week|\b7[ -]?d|seven`)
	fiveHourPattern = regexp.MustCompile(`(?i)\b5[ -]?h|five`)
)

// bucketLabel names the window by its first text that says "weekly" or "5
// hours", and otherwise by the first text it has, sanitized and capped.
func bucketLabel(bucket map[string]json.RawMessage) string {
	first := ""
	for _, key := range bucketKindKeys() {
		text := rawText(bucket[key])
		switch {
		case text == "":
		case weeklyPattern.MatchString(text):
			return labelWeekly
		case fiveHourPattern.MatchString(text):
			return labelFiveHour
		case first == "":
			first = text
		}
	}
	return vendor.SanitizeQuotaText(first, vendor.MaxQuotaLabelRunes)
}

// firstText is the first non-empty string among keys, or empty.
func firstText(fields map[string]json.RawMessage, keys []string) string {
	for _, key := range keys {
		if text := rawText(fields[key]); text != "" {
			return text
		}
	}
	return ""
}

// rawText reads a JSON string field and ignores any other type.
func rawText(raw json.RawMessage) string {
	var text string
	if json.Unmarshal(raw, &text) != nil {
		return ""
	}
	return text
}
