package transcript

import "strings"

// The inline reader behind AnnotateText: one line at a time.

func (s *scanner) scanLine(line string, base int) { s.scanSpan(line, base, 0, len(line)) }

// scanSpan reads line[from:to]; a link's text is read again as a span of its own.
func (s *scanner) scanSpan(line string, base, from, to int) {
	for i := from; i < to; {
		switch c := line[i]; {
		case c == '\\':
			i += 2
		case c == '`':
			i = s.codeSpan(line, base, i)
		case c == '!' && strings.HasPrefix(line[i:], "!["):
			i = s.bracket(line, base, i+1, true)
		case c == '[':
			i = s.bracket(line, base, i, false)
		case c == '<':
			i = s.autolink(line, i)
		case (c == 'h' || c == 'H') && boundaryBefore(line, i):
			i = s.bareURL(line, i)
		default:
			i++
		}
	}
}

// codeSpan reads a backtick span at i; the content that names a file becomes a file reference. It returns
// where the scan goes on.
func (s *scanner) codeSpan(line string, base, i int) int {
	run := len(line[i:]) - len(strings.TrimLeft(line[i:], "`"))
	open := i + run
	for j := open; j < len(line); {
		next := strings.IndexByte(line[j:], '`')
		if next < 0 {
			break
		}
		start := j + next
		length := len(line[start:]) - len(strings.TrimLeft(line[start:], "`"))
		if length == run {
			content := line[open:start]
			if ref, ok := ParseFileRef(content); ok {
				from := open + strings.Index(content, strings.TrimSpace(content))
				s.addFileRef(FileRefCode, base+from, base+from+len(strings.TrimSpace(content)), strings.TrimSpace(content), ref)
			}
			return start + length
		}
		j = start + length
	}
	return open
}

// bracket reads "[text](target)" with the "[" at i. A link is recorded and its text is read on its own (an
// image can be a link's text), so its target is not read again as a bare URL; an image skips its construct.
func (s *scanner) bracket(line string, base, i int, image bool) int {
	closing := matchBracket(line, i)
	if closing < 0 || closing+1 >= len(line) || line[closing+1] != '(' {
		return i + 1
	}
	target, after, ok := readDestination(line, closing+2)
	if !ok {
		return i + 1
	}
	if image {
		s.addImage(target)
		return after
	}
	s.addLink(target)
	s.scanSpan(line, base, i+1, closing)
	return after
}

// matchBracket finds the "]" that closes the "[" at i, nesting brackets and honouring backslash escapes.
func matchBracket(line string, i int) int {
	depth := 0
	for j := i; j < len(line); j++ {
		switch line[j] {
		case '\\':
			j++
		case '[':
			depth++
		case ']':
			depth--
			if depth == 0 {
				return j
			}
		}
	}
	return -1
}

// readDestination reads a link target from i, "<...>" or up to a space or the unbalanced ")", then an
// optional title, then the ")". It returns the target and the index after the ")".
func readDestination(line string, i int) (string, int, bool) {
	for i < len(line) && line[i] == ' ' {
		i++
	}
	target, after, ok := readTarget(line, i)
	if !ok {
		return "", 0, false
	}
	closing := strings.IndexByte(line[after:], ')')
	if closing < 0 {
		return "", 0, false
	}
	if rest := strings.TrimSpace(line[after : after+closing]); rest != "" && rest[0] != '"' && rest[0] != '\'' {
		return "", 0, false
	}
	return target, after + closing + 1, true
}

// readTarget reads the address itself: inside "<>", or up to a space or the ")" that closes the link.
func readTarget(line string, i int) (string, int, bool) {
	if i < len(line) && line[i] == '<' {
		end := strings.IndexByte(line[i:], '>')
		if end < 0 {
			return "", 0, false
		}
		return line[i+1 : i+end], i + end + 1, true
	}
	start, depth := i, 0
	for i < len(line) && line[i] != ' ' {
		switch line[i] {
		case '\\':
			i++
		case '(':
			depth++
		case ')':
			if depth == 0 {
				return line[start:i], i, true
			}
			depth--
		}
		i++
	}
	if i > len(line) {
		return "", 0, false
	}
	return line[start:i], i, true
}

// autolink reads "<http://...>" or "<mailto:...>" with the "<" at i.
func (s *scanner) autolink(line string, i int) int {
	end := strings.IndexByte(line[i:], '>')
	if end < 0 {
		return i + 1
	}
	inner := line[i+1 : i+end]
	lower := strings.ToLower(inner)
	if !strings.ContainsAny(inner, " <") && (strings.HasPrefix(lower, "http://") || strings.HasPrefix(lower, "https://") || strings.HasPrefix(lower, "mailto:")) {
		s.addLink(inner)
		return i + end + 1
	}
	return i + 1
}

// boundaryBefore is true when i starts a word: a URL inside a word ("xhttps://") is not a link.
func boundaryBefore(line string, i int) bool {
	if i == 0 {
		return true
	}
	c := line[i-1]
	return (c < 'a' || c > 'z') && (c < 'A' || c > 'Z') && (c < '0' || c > '9')
}

// bareURL reads an http(s) URL that stands in the text, up to a space or "<", without the punctuation that
// ends a sentence or an unbalanced closing bracket.
func (s *scanner) bareURL(line string, i int) int {
	lower := strings.ToLower(line[i:])
	if !strings.HasPrefix(lower, "http://") && !strings.HasPrefix(lower, "https://") {
		return i + 1
	}
	end := i
	for end < len(line) && line[end] != ' ' && line[end] != '\t' && line[end] != '<' {
		end++
	}
	target := trimURLEnd(line[i:end])
	s.addLink(target)
	return i + max(len(target), 1)
}

func trimURLEnd(target string) string {
	for target != "" {
		last := target[len(target)-1]
		switch {
		case strings.IndexByte(".,;:!?'\"*_~", last) >= 0:
		case last == ')' && strings.Count(target, ")") > strings.Count(target, "("):
		case last == ']' && strings.Count(target, "]") > strings.Count(target, "["):
		default:
			return target
		}
		target = target[:len(target)-1]
	}
	return target
}
