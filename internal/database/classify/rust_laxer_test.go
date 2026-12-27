package classify

import (
	"slices"
	"strings"
	"testing"
)

// laxer says what the port lets through that this package holds back. The port
// may be stricter: it takes every way the server could read a text, so it may
// cut a text into other statements than this package does.
func laxer(sql string, want, got portReading) string {
	if want.Denied != "" && got.Denied == "" {
		return "a denied name passes"
	}
	for _, w := range want.Statements {
		// The port's statements that hold some of this one.
		over := slices.DeleteFunc(slices.Clone(got.Statements), func(g portStatement) bool { return g.Start >= w.End || w.Start >= g.End })
		if how := lost(w, over); how != "" {
			return how
		}
	}
	if !keepsNoMore(kept(sql, got), kept(sql, want)) {
		return "more is kept in the history"
	}
	return ""
}

// lost says which of the flags of w none of the statements over it keeps.
func lost(w portStatement, over []portStatement) string {
	switch {
	case len(over) == 0:
		return "a statement is lost"
	case w.Kind != Read && !slices.ContainsFunc(over, func(g portStatement) bool { return g.Kind != Read }):
		return "a statement is read more freely"
	case w.Mutates && !slices.ContainsFunc(over, func(g portStatement) bool { return g.Mutates }):
		return "a change is not seen"
	case w.Alters && !slices.ContainsFunc(over, func(g portStatement) bool { return g.Alters }):
		return "a change of the session is not seen"
	case w.NoWhere && !slices.ContainsFunc(over, func(g portStatement) bool { return g.NoWhere || g.Kind == Unknown }):
		return "a missing WHERE is not seen"
	}
	return ""
}

// keepsNoMore says everything the port's history keeps, piece by piece and in
// order, the one of this package keeps too.
func keepsNoMore(port, own string) bool {
	// The placeholders of both redactions.
	hidden := strings.NewReplacer(redactedStatement, "\x00", "/* «redacted» */", "\x00", redactedLiteral, "\x00")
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

// kept is what the history would store.
func kept(sql string, r portReading) string {
	if r.Redacted != nil {
		return *r.Redacted
	}
	return sql
}

// The comparison of the fuzz sees a loss also where the two cut a text into a
// different number of statements.
func TestRustLaxerSeesWhatAnotherCutLoses(t *testing.T) {
	t.Parallel()
	write := portStatement{Start: 0, End: 20, Kind: Write, Mutates: true, NoWhere: true}
	half := func(from, to int, k Kind, mutates, noWhere bool) portStatement {
		return portStatement{Start: from, End: to, Kind: k, Mutates: mutates, NoWhere: noWhere}
	}
	want := portReading{Statements: []portStatement{write}}
	for name, got := range map[string][]portStatement{
		"lost":             {half(30, 40, Write, true, true)},
		"read":             {half(0, 9, Read, true, true), half(10, 20, Read, false, false)},
		"no change":        {half(0, 9, Read, false, true), half(10, 20, Write, false, false)},
		"no missing WHERE": {half(0, 9, Read, false, false), half(10, 20, Write, true, false)},
	} {
		if laxer("", want, portReading{Statements: got}) == "" {
			t.Errorf("%s: the loss passes", name)
		}
	}
	stricter := portReading{Statements: []portStatement{half(0, 9, Read, false, false), half(10, 20, Write, true, true)}}
	if how := laxer("", want, stricter); how != "" {
		t.Errorf("a stricter cut: %s", how)
	}
}
