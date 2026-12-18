package transcript

import (
	"strconv"
	"strings"
)

func itoa(value int64) string { return strconv.FormatInt(value, 10) }

// trimTenth rounds to one decimal and drops a trailing ".0".
func trimTenth(value float64) string {
	return strings.TrimSuffix(strconv.FormatFloat(value, 'f', 1, 64), ".0")
}

// plural picks the singular for one and the plural otherwise.
func plural(count int64, one, many string) string {
	if count == 1 {
		return itoa(count) + " " + one
	}
	return itoa(count) + " " + many
}

// oneLine collapses every run of whitespace to one space.
func oneLine(text string) string { return strings.Join(strings.Fields(text), " ") }
