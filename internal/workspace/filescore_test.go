package workspace

import (
	"slices"
	"testing"
)

const scoreMainGo = "main.go"

func rank(query string, paths ...string) []string {
	tokens := queryTokens(query)
	var cands []candidate
	for _, p := range paths {
		if s, ok := scorePath(p, tokens); ok {
			cands = append(cands, candidate{root: 0, path: p, score: s})
		}
	}
	slices.SortFunc(cands, compareCandidates)
	out := make([]string, 0, len(cands))
	for _, c := range cands {
		out = append(out, c.path)
	}
	return out
}

func TestScoreRanksBasenameAndWordStartsFirst(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		name, query string
		paths, want []string
	}{
		{"exact name first", scoreMainGo, []string{"cmd/main.go.bak", scoreMainGo, "x/other.go"}, []string{scoreMainGo, "cmd/main.go.bak"}},
		{"basename beats directory match", "svc", []string{"svc/a/b.go", "internal/svc.go"}, []string{"internal/svc.go", "svc/a/b.go"}},
		{"subsequence", "ifs", []string{"internal/files.go", "readme.md"}, []string{"internal/files.go"}},
		{"case insensitive", "README", []string{"docs/readme.md", "src/a.go"}, []string{"docs/readme.md"}},
		{"camel boundary", "fb", []string{"src/fooBar.ts", "src/fxxbxx.ts"}, []string{"src/fooBar.ts", "src/fxxbxx.ts"}},
		{"two tokens", "srv go", []string{"internal/server/main.go", "internal/server/main.ts"}, []string{"internal/server/main.go"}},
		{"no match", "zzz", []string{ignGoA}, []string{}},
		{"tie shorter path first", "a", []string{"zz/a", "a/a/a"}, []string{"zz/a", "a/a/a"}},
		{"empty query shallow first", "", []string{"a/b/c.go", "z.go", "a/b.go"}, []string{"z.go", "a/b.go", "a/b/c.go"}},
		{"unicode", "đơn", []string{"docs/Đơn-giản.md", "x.md"}, []string{"docs/Đơn-giản.md"}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			if got := rank(tc.query, tc.paths...); !slices.Equal(got, tc.want) {
				t.Fatalf("rank(%q) = %v, want %v", tc.query, got, tc.want)
			}
		})
	}
}

func TestQueryTokensAreBounded(t *testing.T) {
	t.Parallel()
	long := make([]byte, 300)
	for i := range long {
		long[i] = 'a'
	}
	toks := queryTokens(string(long) + " b c d e f g h i j")
	if len(toks) != queryTokensMax || len(toks[0]) != queryTokenRunesMax {
		t.Fatalf("tokens = %d (first %d runes), want %d (first %d)", len(toks), len(toks[0]), queryTokensMax, queryTokenRunesMax)
	}
}

func TestCompareCandidatesIsTotal(t *testing.T) {
	t.Parallel()
	a := candidate{root: 0, path: "b", score: 1}
	b := candidate{root: 1, path: "a", score: 1}
	if compareCandidates(a, b) >= 0 || compareCandidates(b, a) <= 0 {
		t.Fatal("equal score and length must order by root")
	}
	c := candidate{root: 0, path: "a", score: 1}
	if compareCandidates(c, a) >= 0 || compareCandidates(c, c) != 0 {
		t.Fatal("same root must order by path")
	}
}
