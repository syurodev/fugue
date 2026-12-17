package apiclient

import (
	"strconv"
	"strings"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// MaxCurlBytes caps the input size of ParseCurl (api-client.mdx §14).
const MaxCurlBytes = 64 * 1024

type curlLexer struct {
	src string
	pos int
}

func tokenizeCurl(raw string) ([]string, error) {
	if len(raw) > MaxCurlBytes {
		return nil, errcode.New(errcode.APIClientLimitExceeded, "curl command exceeds 64 KiB limit")
	}
	if !utf8.ValidString(raw) {
		return nil, errcode.New(errcode.APIClientInvalid, "curl command must be valid UTF-8")
	}
	if strings.ContainsRune(raw, 0) {
		return nil, errcode.New(errcode.APIClientInvalid, "curl command must not contain NUL bytes")
	}
	lex := &curlLexer{src: raw}
	var tokens []string
	for lex.skipSpace() {
		tok, err := lex.readToken()
		if err != nil {
			return nil, err
		}
		tokens = append(tokens, tok)
	}
	if len(tokens) == 0 {
		return nil, errcode.New(errcode.APIClientInvalid, "curl command is empty")
	}
	return tokens, nil
}

func (l *curlLexer) skipSpace() bool {
	for l.pos < len(l.src) {
		if l.consumeLineContinuation() {
			continue
		}
		b := l.src[l.pos]
		if b == ' ' || b == '\t' || b == '\n' || b == '\r' {
			l.pos++
			continue
		}
		if b == '#' {
			l.skipComment()
			continue
		}
		return true
	}
	return false
}

func (l *curlLexer) skipComment() {
	for l.pos < len(l.src) && l.src[l.pos] != '\n' {
		l.pos++
	}
}

func (l *curlLexer) consumeLineContinuation() bool {
	if l.pos+1 >= len(l.src) || l.src[l.pos] != '\\' {
		return false
	}
	if l.src[l.pos+1] == '\n' {
		l.pos += 2
		return true
	}
	if l.pos+2 < len(l.src) && l.src[l.pos+1] == '\r' && l.src[l.pos+2] == '\n' {
		l.pos += 3
		return true
	}
	return false
}

func (l *curlLexer) readToken() (string, error) {
	var b strings.Builder
	for l.pos < len(l.src) {
		if l.consumeLineContinuation() {
			continue
		}
		ch := l.src[l.pos]
		if ch == ' ' || ch == '\t' || ch == '\n' || ch == '\r' {
			break
		}
		if err := l.readSegment(&b, ch); err != nil {
			return "", err
		}
	}
	return b.String(), nil
}

func (l *curlLexer) readSegment(b *strings.Builder, ch byte) error {
	switch ch {
	case '\'':
		return l.readSingleQuoted(b)
	case '"':
		return l.readDoubleQuoted(b)
	case '$':
		if l.pos+1 < len(l.src) && l.src[l.pos+1] == '\'' {
			return l.readANSICQuoted(b)
		}
		b.WriteByte(ch)
		l.pos++
		return nil
	case '\\':
		l.pos++
		if l.pos < len(l.src) {
			b.WriteByte(l.src[l.pos])
			l.pos++
		}
		return nil
	default:
		b.WriteByte(ch)
		l.pos++
		return nil
	}
}

func (l *curlLexer) readSingleQuoted(b *strings.Builder) error {
	l.pos++ // skip opening '
	start := l.pos
	for l.pos < len(l.src) {
		if l.src[l.pos] == '\'' {
			b.WriteString(l.src[start:l.pos])
			l.pos++
			return nil
		}
		l.pos++
	}
	return errcode.New(errcode.APIClientInvalid, "unterminated single quote in curl command")
}

func (l *curlLexer) readDoubleQuoted(b *strings.Builder) error {
	l.pos++ // skip opening "
	for l.pos < len(l.src) {
		if l.consumeLineContinuation() {
			continue
		}
		ch := l.src[l.pos]
		if ch == '"' {
			l.pos++
			return nil
		}
		if ch == '\\' && l.pos+1 < len(l.src) {
			l.writeDoubleEscaped(b, l.src[l.pos+1])
			l.pos += 2
			continue
		}
		b.WriteByte(ch)
		l.pos++
	}
	return errcode.New(errcode.APIClientInvalid, "unterminated double quote in curl command")
}

func (l *curlLexer) writeDoubleEscaped(b *strings.Builder, next byte) {
	switch next {
	case '"', '\\', '$', '`':
		b.WriteByte(next)
	default:
		b.WriteByte('\\')
		b.WriteByte(next)
	}
}

func (l *curlLexer) readANSICQuoted(b *strings.Builder) error {
	l.pos += 2 // skip $'
	for l.pos < len(l.src) {
		ch := l.src[l.pos]
		if ch == '\'' {
			l.pos++
			return nil
		}
		if ch == '\\' && l.pos+1 < len(l.src) {
			l.writeANSIEscaped(b)
			continue
		}
		b.WriteByte(ch)
		l.pos++
	}
	return errcode.New(errcode.APIClientInvalid, "unterminated ANSI-C quote in curl command")
}

func (l *curlLexer) writeANSIEscaped(b *strings.Builder) {
	l.pos++ // skip \
	esc := l.src[l.pos]
	l.pos++
	switch esc {
	case 'n':
		b.WriteByte('\n')
	case 'r':
		b.WriteByte('\r')
	case 't':
		b.WriteByte('\t')
	case '\\', '\'', '"':
		b.WriteByte(esc)
	case 'x':
		if l.pos+2 <= len(l.src) {
			if v, err := strconv.ParseUint(l.src[l.pos:l.pos+2], 16, 8); err == nil {
				b.WriteByte(byte(v))
				l.pos += 2
				return
			}
		}
		b.WriteString(`\x`)
	default:
		b.WriteByte('\\')
		b.WriteByte(esc)
	}
}
