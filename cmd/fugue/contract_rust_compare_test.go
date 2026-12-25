package main

import (
	"encoding/json"
	"fmt"
	"maps"
	"slices"

	"github.com/google/go-cmp/cmp"
)

// contractGap is a known difference between the hosts, pinned on both sides:
// it fails as soon as either host answers otherwise, the day fugue-hostd
// catches up included.
type contractGap struct {
	// step names the observation, and field one of its fields; an empty field
	// is the whole observation.
	step, field string
	// goWant and rustWant are the two values as JSON; absent for no field.
	goWant, rustWant string
}

const absent = "absent"

// contractDiff compares what the two hosts showed, step by step and in order.
// It returns what is wrong; nothing means the hosts agree but for the gaps.
func contractDiff(goSeen, rustSeen []observation, gaps []contractGap) []string {
	goSeen, rustSeen = slices.Clone(goSeen), slices.Clone(rustSeen)
	var problems []string
	for _, gap := range gaps {
		if canonical(gap.goWant) == canonical(gap.rustWant) {
			problems = append(problems, fmt.Sprintf("gap %q %q pins no difference", gap.step, gap.field))
		}
		problems = append(problems, takeGap(goSeen, probeGoHost, gap, gap.goWant)...)
		problems = append(problems, takeGap(rustSeen, probeRustHost, gap, gap.rustWant)...)
	}
	if diff := cmp.Diff(goSeen, rustSeen); diff != "" {
		problems = append(problems, "the hosts differ (-go +rust):\n"+diff)
	}
	return problems
}

// takeGap checks one side of a gap and masks what it covered.
func takeGap(seen []observation, host string, gap contractGap, want string) []string {
	at := slices.IndexFunc(seen, func(o observation) bool { return o.Step == gap.step })
	if at < 0 {
		return []string{fmt.Sprintf("gap %q: the %s host has no such step", gap.step, host)}
	}
	got, fields := seen[at].Value, map[string]any(nil)
	present := true
	if gap.field != "" {
		original, ok := seen[at].Value.(map[string]any)
		if !ok {
			return []string{fmt.Sprintf("gap %q %q: the %s step has no fields", gap.step, gap.field, host)}
		}
		fields = maps.Clone(original)
		got, present = fields[gap.field]
	}
	text := absent
	if present {
		text = encoded(got)
	}
	if gap.field == "" {
		seen[at].Value = "gap"
	} else {
		delete(fields, gap.field)
		seen[at].Value = fields
	}
	if text != canonical(want) {
		return []string{fmt.Sprintf("gap %q %q: the %s host shows\n%s\nnot the pinned\n%s", gap.step, gap.field, host, text, want)}
	}
	return nil
}

func encoded(value any) string {
	raw, err := json.Marshal(value)
	if err != nil {
		return err.Error()
	}
	return string(raw)
}

// canonical rewrites a pinned JSON text the way encoded writes a value.
func canonical(text string) string {
	value, err := decodeJSON([]byte(text))
	if err != nil {
		return text
	}
	return encoded(value)
}
