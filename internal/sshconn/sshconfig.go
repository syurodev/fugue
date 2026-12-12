package sshconn

import (
	"bytes"
	"strconv"
	"strings"
)

// Import limits (ssh.mdx §6).
const (
	// MaxConfigFileBytes is the largest ssh_config file the importer reads.
	MaxConfigFileBytes = 256 * 1024
	// MaxConfigLineBytes is the longest line it accepts.
	MaxConfigLineBytes = 4 * 1024
	// MaxIncludeFiles is the most files read in one import, the main file included.
	MaxIncludeFiles = 8
	// MaxIncludeDepth is the deepest Include nesting.
	MaxIncludeDepth = 3
)

// Reason codes of an ImportIssue. They never carry file content.
const (
	ReasonFileTooLarge        = "file_too_large"
	ReasonLineTooLong         = "line_too_long"
	ReasonUnreadable          = "unreadable"
	ReasonNotRegular          = "not_regular_file"
	ReasonIncludeOutside      = "include_outside_ssh_dir"
	ReasonIncludeLoop         = "include_loop"
	ReasonIncludeDepth        = "include_too_deep"
	ReasonIncludeFileLimit    = "include_file_limit"
	ReasonIncludeNoMatch      = "include_not_found_or_outside"
	ReasonIncludePatternDepth = "include_pattern_too_deep"
	ReasonIncludeMatchLimit   = "include_match_limit"
	ReasonMainOutsideHome     = "config_outside_home"
	ReasonInvalidHost         = "invalid_host"
	ReasonInvalidUser         = "invalid_user"
	ReasonInvalidPort         = "invalid_port"
	ReasonInvalidName         = "invalid_name"
	ReasonInvalidKeyPath      = "invalid_key_path"
	ReasonInvalidJump         = "invalid_proxy_jump"
)

// ImportCandidate is one host read from ~/.ssh/config. Nothing is saved until
// the user saves it.
type ImportCandidate struct {
	Alias   string
	Host    string
	Port    int
	User    string
	KeyPath string
	// ProxyJump is the first hop as written, for the client to match against
	// other candidates. It is never resolved or run here.
	ProxyJump string
}

// ImportIssue says that part of the input was skipped. File is 0 for the main
// file and 1 and up for included files in reading order.
type ImportIssue struct {
	File   int
	Line   int
	Reason string
}

// ImportResult is what ImportCandidates returns.
type ImportResult struct {
	Candidates []ImportCandidate
	Issues     []ImportIssue
}

// parseEnv holds the values %d, %u and ~ expand to in IdentityFile.
type parseEnv struct {
	home string
	user string
}

// hostBlock collects the keywords of one Host block. First value wins, as in
// OpenSSH.
type hostBlock struct {
	line      int
	aliases   []string
	hostName  string
	port      string
	user      string
	identity  string
	proxyJump string
	seenHost  bool
	seenPort  bool
	seenUser  bool
	seenIdent bool
	seenJump  bool
}

// parser turns ssh_config text into candidates. It reads six keywords and
// ignores every other line without looking at it: ProxyCommand, LocalCommand,
// PermitLocalCommand, Match, KnownHostsCommand, IdentityAgent and the rest
// are never interpreted, so nothing in a file can make the importer run a
// command (SSH-09).
type parser struct {
	env    parseEnv
	cands  []ImportCandidate
	issues []ImportIssue
	// include is called for an Include line with the raw patterns; nil
	// ignores includes.
	include func(file, line, depth int, patterns []string)
	file    int
}

func (p *parser) issue(line int, reason string) {
	p.issues = append(p.issues, ImportIssue{File: p.file, Line: line, Reason: reason})
}

// parseFile parses one file's bytes. It reports false when the file as a whole
// is refused (too large or a line too long).
func (p *parser) parseFile(data []byte, depth int) bool {
	lines, ok := p.splitLines(data)
	if !ok {
		return false
	}
	// cur is nil before the first Host, after a Match and under a wildcard
	// Host: those directives apply to no candidate.
	var cur *hostBlock
	flush := func() {
		if cur != nil {
			p.finish(cur)
		}
		cur = nil
	}
	for i, raw := range lines {
		lineNo := i + 1
		kw, rest, isDirective := splitDirective(raw)
		if !isDirective {
			continue
		}
		switch kw {
		case "host":
			flush()
			cur = p.startBlock(lineNo, rest)
		case "match":
			flush()
		case "include":
			if p.include != nil {
				p.include(p.file, lineNo, depth, tokens(rest))
			}
		default:
			if cur != nil {
				cur.set(kw, rest)
			}
		}
	}
	flush()
	return true
}

// splitLines enforces the size limits and splits the file into lines. It
// reports false, with an issue, when the file is refused as a whole.
func (p *parser) splitLines(data []byte) ([][]byte, bool) {
	if len(data) > MaxConfigFileBytes {
		p.issue(0, ReasonFileTooLarge)
		return nil, false
	}
	lines := bytes.Split(data, []byte{'\n'})
	for i, l := range lines {
		if len(l) > MaxConfigLineBytes {
			p.issue(i+1, ReasonLineTooLong)
			return nil, false
		}
	}
	return lines, true
}

// splitDirective returns the lowercased keyword and the remaining text of a
// line, or false for a blank or comment line. The keyword and value may be
// separated by whitespace or "=".
func splitDirective(raw []byte) (string, string, bool) {
	line := strings.TrimSpace(string(bytes.TrimSuffix(raw, []byte{'\r'})))
	if line == "" || line[0] == '#' {
		return "", "", false
	}
	end := strings.IndexAny(line, " \t=")
	if end < 0 {
		return strings.ToLower(line), "", true
	}
	rest := strings.TrimLeft(line[end:], " \t")
	rest = strings.TrimPrefix(rest, "=")
	return strings.ToLower(line[:end]), strings.TrimSpace(rest), true
}

// tokens splits a value on whitespace, honoring double quotes.
func tokens(s string) []string {
	var out []string
	var cur strings.Builder
	inQuote, has := false, false
	for _, r := range s {
		switch {
		case r == '"':
			inQuote, has = !inQuote, true
		case (r == ' ' || r == '\t') && !inQuote:
			if has {
				out = append(out, cur.String())
				cur.Reset()
				has = false
			}
		default:
			cur.WriteRune(r)
			has = true
		}
	}
	if has {
		out = append(out, cur.String())
	}
	return out
}

func firstToken(s string) string {
	if t := tokens(s); len(t) > 0 {
		return t[0]
	}
	return ""
}

// startBlock opens a block for the non-wildcard patterns of a Host line, or
// returns nil when every pattern is a wildcard or a negation.
func (p *parser) startBlock(line int, rest string) *hostBlock {
	b := &hostBlock{line: line}
	for _, pat := range tokens(rest) {
		if strings.ContainsAny(pat, "*?!") || pat == "" {
			continue
		}
		b.aliases = append(b.aliases, pat)
	}
	if len(b.aliases) == 0 {
		return nil
	}
	return b
}

func (b *hostBlock) set(kw, rest string) {
	switch kw {
	case "hostname":
		if !b.seenHost {
			b.hostName, b.seenHost = firstToken(rest), true
		}
	case "port":
		if !b.seenPort {
			b.port, b.seenPort = firstToken(rest), true
		}
	case "user":
		if !b.seenUser {
			b.user, b.seenUser = firstToken(rest), true
		}
	case "identityfile":
		if !b.seenIdent {
			b.identity, b.seenIdent = firstToken(rest), true
		}
	case "proxyjump":
		if !b.seenJump {
			first, _, _ := strings.Cut(rest, ",")
			b.proxyJump, b.seenJump = firstToken(first), true
		}
	}
}

// finish validates a block and adds one candidate per alias. A hostile or
// malformed host, user or port refuses the candidate with a reason code; a bad
// key path or jump only drops that field.
func (p *parser) finish(b *hostBlock) {
	for _, alias := range b.aliases {
		if c, reason := p.candidate(alias, b); reason != "" {
			p.issue(b.line, reason)
		} else {
			p.cands = append(p.cands, c)
		}
	}
	// Dropped fields are reported once per block.
	if b.identity != "" {
		if _, ok := p.expandKeyPath(b.identity); !ok {
			p.issue(b.line, ReasonInvalidKeyPath)
		}
	}
	if b.proxyJump != "" && !strings.EqualFold(b.proxyJump, "none") && !validJumpHop(b.proxyJump) {
		p.issue(b.line, ReasonInvalidJump)
	}
}

func (p *parser) candidate(alias string, b *hostBlock) (ImportCandidate, string) {
	if ValidateName(alias) != nil {
		return ImportCandidate{}, ReasonInvalidName
	}
	host := b.hostName
	if host == "" {
		host = alias
	}
	if ValidateHost(host) != nil {
		return ImportCandidate{}, ReasonInvalidHost
	}
	c := ImportCandidate{Alias: alias, Host: host, Port: DefaultPort}
	if b.port != "" {
		n, err := strconv.Atoi(b.port)
		if err != nil || ValidatePort(n) != nil {
			return ImportCandidate{}, ReasonInvalidPort
		}
		c.Port = n
	}
	if b.user != "" {
		if ValidateUser(b.user) != nil {
			return ImportCandidate{}, ReasonInvalidUser
		}
		c.User = b.user
	}
	p.optionalFields(&c, b)
	return c, ""
}

// optionalFields fills the key path and the jump when they are valid; an
// invalid one is simply left out.
func (p *parser) optionalFields(c *ImportCandidate, b *hostBlock) {
	if kp, ok := p.expandKeyPath(b.identity); ok && b.identity != "" {
		c.KeyPath = kp
	}
	if validJumpHop(b.proxyJump) {
		c.ProxyJump = b.proxyJump
	}
}

// expandKeyPath expands %d, %u and a leading ~ and checks the result is a
// valid key path. Other tokens stay literal.
func (p *parser) expandKeyPath(v string) (string, bool) {
	v = strings.ReplaceAll(v, "%d", p.env.home)
	v = strings.ReplaceAll(v, "%u", p.env.user)
	if v == "~" || strings.HasPrefix(v, "~/") {
		v = p.env.home + strings.TrimPrefix(v, "~")
	}
	if ValidateKeyPath(v) != nil {
		return "", false
	}
	return v, true
}

// validJumpHop accepts [user@]host[:port] with the host character set, and
// "none" is dropped. A leading "-" is refused.
func validJumpHop(h string) bool {
	if h == "" || strings.EqualFold(h, "none") || h[0] == '-' || len(h) > MaxHostBytes+MaxUserBytes+8 {
		return false
	}
	for i := range len(h) {
		if c := h[i]; !isHostChar(c) && strings.IndexByte("@[]", c) < 0 {
			return false
		}
	}
	return true
}

// ParseSSHConfig parses the bytes of one ssh_config file with Include lines
// ignored. It is the pure core the importer and the fuzz test share.
func ParseSSHConfig(data []byte, home, localUser string) ImportResult {
	p := &parser{env: parseEnv{home: home, user: localUser}}
	p.parseFile(data, 0)
	return ImportResult{Candidates: p.cands, Issues: p.issues}
}
