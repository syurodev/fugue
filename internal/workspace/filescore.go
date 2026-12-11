package workspace

import (
	"strings"
	"unicode"
	"unicode/utf8"
)

// Ranking of Quick open (file editor §5.1). A query is split on spaces; every
// token must be a case-insensitive subsequence of the path, and the score is the
// sum over tokens, so "srv go" finds "internal/server/main.go". Per token a
// match scores more for characters that follow each other, that start a path
// segment or a word, and that lie in the file name; a token found whole in the
// file name, at its start or as the whole name earns a bonus. Equal scores are
// ordered by the caller (shorter path, root order, path). No file content is
// read.

const (
	scoreChar          = 1
	scoreConsecutive   = 5
	scoreBoundary      = 4
	scoreInBase        = 3
	scoreBaseSubseq    = 25
	scoreBaseContains  = 40
	scoreBasePrefix    = 30
	scoreBaseWhole     = 60
	scoreDepthPenalty  = 1
	queryTokensMax     = 8
	queryTokenRunesMax = 64
)

// queryTokens splits a query into lowercase rune tokens, bounded in count and
// length so one request cannot make a scan expensive.
func queryTokens(query string) [][]rune {
	var out [][]rune
	for _, field := range strings.Fields(strings.ToLower(query)) {
		runes := []rune(field)
		if len(runes) > queryTokenRunesMax {
			runes = runes[:queryTokenRunesMax]
		}
		if out = append(out, runes); len(out) == queryTokensMax {
			break
		}
	}
	return out
}

// scorePath returns the score of path for the tokens and whether every token
// matched. With no tokens every path matches and shallower paths score higher.
func scorePath(path string, tokens [][]rune) (int, bool) {
	if len(tokens) == 0 {
		return -scoreDepthPenalty * strings.Count(path, "/"), true
	}
	baseAt := strings.LastIndexByte(path, '/') + 1
	lowerBase := strings.ToLower(path[baseAt:])
	total := 0
	for _, tok := range tokens {
		s, ok := scoreToken(path, baseAt, lowerBase, tok)
		if !ok {
			return 0, false
		}
		total += s
	}
	return total, true
}

func scoreToken(path string, baseAt int, lowerBase string, tok []rune) (int, bool) {
	if isSubsequence(lowerBase, string(tok)) {
		// Match inside the file name only: a greedy match from the start of the
		// path would take its letters from the directories.
		var before rune
		if baseAt > 0 {
			before = '/'
		}
		score, _ := matchRunes(path[baseAt:], 0, before, tok)
		return score + baseBonus(lowerBase, string(tok)), true
	}
	score, ok := matchRunes(path, baseAt, 0, tok)
	return score, ok
}

// matchRunes greedily matches tok as a subsequence of s, scoring the characters
// at or after baseAt as part of the file name; before is the rune preceding s.
func matchRunes(s string, baseAt int, before rune, tok []rune) (int, bool) {
	score, qi, prevEnd, prev := 0, 0, -1, before
	for i, r := range s {
		if qi < len(tok) && unicode.ToLower(r) == tok[qi] {
			score += charScore(i, r, prev, prevEnd, baseAt)
			qi++
			prevEnd = i + utf8.RuneLen(r)
		}
		prev = r
	}
	return score, qi == len(tok)
}

// charScore is the score of the matched rune r at byte index i: prev is the
// rune before it (0 at the start of the string) and prevEnd where the previous
// match ended.
func charScore(i int, r, prev rune, prevEnd, baseAt int) int {
	score := scoreChar
	if prevEnd == i {
		score += scoreConsecutive
	}
	if prev == 0 && i == 0 || prev != 0 && isWordBoundary(prev, r) {
		score += scoreBoundary
	}
	if i >= baseAt {
		score += scoreInBase
	}
	return score
}

// baseBonus rewards a token that lies in the file name.
func baseBonus(lowerBase, tok string) int {
	stem := strings.TrimSuffix(lowerBase, lowerExt(lowerBase))
	switch {
	case lowerBase == tok || stem == tok:
		return scoreBaseWhole
	case strings.HasPrefix(lowerBase, tok):
		return scoreBasePrefix
	case strings.Contains(lowerBase, tok):
		return scoreBaseContains
	case isSubsequence(lowerBase, tok):
		return scoreBaseSubseq
	}
	return 0
}

func lowerExt(name string) string {
	if i := strings.LastIndexByte(name, '.'); i > 0 {
		return name[i:]
	}
	return ""
}

func isSubsequence(s, sub string) bool {
	rest := []rune(sub)
	for _, r := range s {
		if len(rest) > 0 && r == rest[0] {
			rest = rest[1:]
		}
	}
	return len(rest) == 0
}

// isWordBoundary reports whether r starts a segment or a word after prev.
func isWordBoundary(prev, r rune) bool {
	switch prev {
	case '/', '.', '_', '-', ' ':
		return true
	}
	return unicode.IsUpper(r) && unicode.IsLower(prev)
}
