package transcript

import "strings"

// The inline reader behind AnnotateText: one line at a time. It is linear in the text: a line's bracket
// pairs are matched once, a link's text is read again only to a small depth, and every step is paid for from
// a per-message budget (scanner.spend), so a hostile message ends the scan early (Truncated) rather than
// costing the host more than a few passes over the text.

// maxScanDepth is how deep a link's text is read as a span of its own.
const maxScanDepth = 8

func (s *scanner) scanLine(line string, base int) {
	s.line, s.noGT, s.gtAt = line, false, -1
	s.match = s.match[:0]
	if strings.IndexByte(line, '[') >= 0 {
		s.matchBrackets(line)
	}
	s.scanSpan(line, base, 0, len(line), 0)
}

// matchBrackets fills s.match with the index of the "]" that closes each "[" (or -1), in one pass, nesting
// brackets and honouring backslash escapes.
func (s *scanner) matchBrackets(line string) {
	for range len(line) {
		s.match = append(s.match, -1)
	}
	stack := s.stack[:0]
	for j := 0; j < len(line); j++ {
		switch line[j] {
		case '\\':
			j++
		case '[':
			stack = append(stack, j)
		case ']':
			if n := len(stack); n > 0 {
				s.match[stack[n-1]] = j
				stack = stack[:n-1]
			}
		}
	}
	s.stack = stack
	s.spend(len(line))
}

// scanSpan reads line[from:to]; a link's text is read again as a span of its own, to maxScanDepth.
func (s *scanner) scanSpan(line string, base, from, to, depth int) {
	for i := from; i < to && s.spend(1); {
		i = s.scanAt(line, base, i, depth)
	}
}

// scanAt reads what starts at i and returns where the scan goes on.
func (s *scanner) scanAt(line string, base, i, depth int) int {
	switch c := line[i]; {
	case c == '\\':
		return i + 2
	case c == '`':
		return s.codeSpan(line, base, i)
	case c == '!' && strings.HasPrefix(line[i:], "!["):
		return s.bracket(line, base, i+1, depth, true)
	case c == '[':
		return s.bracket(line, base, i, depth, false)
	case c == '<':
		return s.autolink(line, i)
	case (c == 'h' || c == 'H') && boundaryBefore(line, i):
		return s.bareURL(line, i)
	}
	return i + 1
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
		if !s.spend(next + length) {
			return len(line)
		}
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
func (s *scanner) bracket(line string, base, i, depth int, image bool) int {
	if len(s.match) == 0 || (!image && depth >= maxScanDepth) {
		return i + 1
	}
	closing := s.match[i]
	if closing < 0 || closing+1 >= len(line) || line[closing+1] != '(' {
		return i + 1
	}
	target, after, ok := s.readDestination(line, closing+2)
	if !ok {
		return i + 1
	}
	if image {
		s.addImage(target, line[i+1:closing])
		return after
	}
	s.addLink(target)
	s.scanSpan(line, base, i+1, closing, depth+1)
	return after
}

// readDestination reads a link target from i, "<...>" or up to a space or the unbalanced ")", then an
// optional title, then the ")". It returns the target and the index after the ")".
func (s *scanner) readDestination(line string, i int) (string, int, bool) {
	for i < len(line) && line[i] == ' ' {
		i++
	}
	target, after, ok := s.readTarget(line, i)
	if !ok {
		return "", 0, false
	}
	closing := strings.IndexByte(line[after:], ')')
	if closing < 0 {
		s.spend(len(line) - after)
		return "", 0, false
	}
	s.spend(closing)
	if rest := strings.TrimSpace(line[after : after+closing]); rest != "" && rest[0] != '"' && rest[0] != '\'' {
		return "", 0, false
	}
	return target, after + closing + 1, true
}

// readTarget reads the address itself: inside "<>", or up to a space or the ")" that closes the link.
func (s *scanner) readTarget(line string, i int) (string, int, bool) {
	if i < len(line) && line[i] == '<' {
		end := strings.IndexByte(line[i:], '>')
		if end < 0 {
			s.spend(len(line) - i)
			return "", 0, false
		}
		s.spend(end)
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
				s.spend(i - start)
				return line[start:i], i, true
			}
			depth--
		}
		i++
	}
	s.spend(min(i, len(line)) - start)
	if i > len(line) {
		return "", 0, false
	}
	return line[start:i], i, true
}

// autolink reads "<http://...>" or "<mailto:...>" with the "<" at i. The next ">" is looked for once: a
// later "<" before it shares it, and a line with none is not searched again.
func (s *scanner) autolink(line string, i int) int {
	if s.noGT {
		return i + 1
	}
	if s.gtAt <= i {
		end := strings.IndexByte(line[i:], '>')
		if end < 0 {
			s.noGT = true
			s.spend(len(line) - i)
			return i + 1
		}
		s.gtAt = i + end
		s.spend(end)
	}
	inner := line[i+1 : s.gtAt]
	if hasURLPrefix(inner, true) && !strings.ContainsAny(inner, " <") {
		s.addLink(inner)
		return s.gtAt + 1
	}
	return i + 1
}

// hasURLPrefix is true when text starts, in any case, with http:// or https://, or with mailto: when mail.
func hasURLPrefix(text string, mail bool) bool {
	return hasFold(text, "http://") || hasFold(text, "https://") || mail && hasFold(text, "mailto:")
}

func hasFold(text, prefix string) bool {
	return len(text) >= len(prefix) && strings.EqualFold(text[:len(prefix)], prefix)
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
	if !hasURLPrefix(line[i:], false) {
		return i + 1
	}
	end := i
	for end < len(line) && line[end] != ' ' && line[end] != '\t' && line[end] != '<' {
		end++
	}
	s.spend(end - i)
	target := trimURLEnd(line[i:end])
	s.addLink(target)
	return i + max(len(target), 1)
}

// trimURLEnd drops the punctuation that ends a sentence and a closing bracket that has no opener in the
// address, in one pass over the counts.
func trimURLEnd(target string) string {
	parens := strings.Count(target, "(") - strings.Count(target, ")")
	squares := strings.Count(target, "[") - strings.Count(target, "]")
	for target != "" {
		last := target[len(target)-1]
		switch {
		case strings.IndexByte(".,;:!?'\"*_~", last) >= 0:
		case last == ')' && parens < 0:
			parens++
		case last == ']' && squares < 0:
			squares++
		default:
			return target
		}
		target = target[:len(target)-1]
	}
	return target
}
