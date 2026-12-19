package app

import (
	"path"
	"strings"
)

// classifyRelayedRisk classifies a relayed vendor confirm request when the host
// received no risk level yet. It returns "", CardRiskMedium or CardRiskHigh.
func classifyRelayedRisk(v *PendingInteractionView) string {
	d := pickDisplayInput(v.Detail)
	switch {
	case d.Found && d.Key == displayKeyCommand:
		return classifyCommandRisk(d.Value)
	case d.Found && d.Key == displayKeyFilePath:
		return classifyPathRisk(d.Value)
	case !d.Object && strings.TrimSpace(v.Detail) != "":
		return classifyCommandRisk(v.Detail)
	case strings.TrimSpace(v.Detail) == "" && strings.TrimSpace(v.Summary) != "":
		return classifyCommandRisk(v.Summary)
	default:
		return ""
	}
}

// escalateRisk returns the higher of two risk levels ("", medium, high).
func escalateRisk(a, b string) string {
	if a == CardRiskHigh || b == CardRiskHigh {
		return CardRiskHigh
	}
	if a == CardRiskMedium || b == CardRiskMedium {
		return CardRiskMedium
	}
	return ""
}

func classifyCommandRisk(cmd string) string {
	lower := strings.ToLower(cmd)
	if hasPipeToShell(lower) || hasRawDangerPattern(lower) {
		return CardRiskHigh
	}
	level := ""
	for _, seg := range splitShellSegments(cmd) {
		level = escalateRisk(level, classifySegmentRisk(seg))
		if level == CardRiskHigh {
			return CardRiskHigh
		}
	}
	return level
}

func hasPipeToShell(lower string) bool {
	for i := 0; i < len(lower); i++ {
		if lower[i] != '|' {
			continue
		}
		if i+1 < len(lower) && lower[i+1] == '|' {
			i++
			continue
		}
		fields := strings.Fields(lower[i+1:])
		if len(fields) == 0 {
			continue
		}
		target := path.Base(fields[0])
		if isShellOrScript(target) {
			return true
		}
	}
	return false
}

func isShellOrScript(name string) bool {
	switch name {
	case "sh", "bash", "zsh", "dash", "ksh", "ash", "python", "python3", "perl", "ruby":
		return true
	}
	return false
}

func hasRawDangerPattern(lower string) bool {
	return strings.Contains(lower, ":(){") ||
		strings.Contains(lower, ">/dev/sd") ||
		strings.Contains(lower, "> /dev/sd") ||
		strings.Contains(lower, ">/dev/nvme") ||
		strings.Contains(lower, "> /dev/nvme")
}

const (
	flagRecursive = "--recursive"
	flagForce     = "--force"
)

// splitShellSegments splits cmd on unquoted ;, &&, ||, |, & and newlines.
func splitShellSegments(cmd string) []string {
	var out []string
	var quote byte
	start := 0
	for i := 0; i < len(cmd); i++ {
		if quote != 0 {
			if endsQuote(cmd, i, quote) {
				quote = 0
			}
			continue
		}
		c := cmd[i]
		if c == '\'' || c == '"' {
			quote = c
			continue
		}
		if !isShellSep(c) {
			continue
		}
		out = appendNonEmpty(out, cmd[start:i])
		if (c == '|' || c == '&') && i+1 < len(cmd) && cmd[i+1] == c {
			i++
		}
		start = i + 1
	}
	return appendNonEmpty(out, cmd[start:])
}

func endsQuote(cmd string, i int, quote byte) bool {
	return cmd[i] == quote && (quote == '\'' || i == 0 || cmd[i-1] != '\\')
}

func isShellSep(c byte) bool {
	return c == ';' || c == '\n' || c == '|' || c == '&'
}

func appendNonEmpty(out []string, raw string) []string {
	if seg := strings.TrimSpace(raw); seg != "" {
		return append(out, seg)
	}
	return out
}

func classifySegmentRisk(seg string) string {
	tokens := strings.Fields(seg)
	if len(tokens) == 0 {
		return ""
	}
	level := redirectRisk(tokens)
	idx := skipCommandPrefixes(tokens, &level)
	if idx >= len(tokens) {
		return level
	}
	name := strings.ToLower(path.Base(unquoteToken(tokens[idx])))
	args := tokens[idx+1:]
	level = escalateRisk(level, classifyNamedCommand(name, args))
	if isMutatingCommand(name, args) {
		for _, a := range args {
			if strings.HasPrefix(a, "-") || a == ">" || a == ">>" {
				continue
			}
			level = escalateRisk(level, classifyPathRisk(a))
		}
	}
	return level
}

func skipCommandPrefixes(tokens []string, level *string) int {
	idx := 0
	for idx < len(tokens) {
		tok := tokens[idx]
		if strings.Contains(tok, "=") && !strings.HasPrefix(tok, "-") && !strings.HasPrefix(tok, "/") {
			idx++
			continue
		}
		switch path.Base(tok) {
		case "sudo", "doas":
			*level = CardRiskHigh
			idx++
		case "env", "command", "nohup", "exec":
			idx++
		default:
			return idx
		}
	}
	return idx
}

func redirectRisk(tokens []string) string {
	level := ""
	for i := range tokens {
		tok := tokens[i]
		switch {
		case tok == ">" || tok == ">>" || tok == "1>" || tok == "1>>" || tok == "2>" || tok == "2>>":
			if i+1 < len(tokens) {
				level = escalateRisk(level, classifyPathRisk(tokens[i+1]))
			}
		case strings.HasPrefix(tok, ">>"):
			level = escalateRisk(level, classifyPathRisk(tok[2:]))
		case strings.HasPrefix(tok, ">") && len(tok) > 1:
			level = escalateRisk(level, classifyPathRisk(tok[1:]))
		}
	}
	return level
}

func classifyNamedCommand(name string, args []string) string {
	switch {
	case isNetworkCommand(name):
		return CardRiskHigh
	case isDiskDestructiveCommand(name):
		return CardRiskHigh
	case name == "rm":
		return classifyRM(args)
	case name == "dd":
		return classifyDD(args)
	case name == "chmod":
		return classifyChmod(args)
	case name == "chown":
		return classifyChown(args)
	case name == "git":
		return classifyGit(args)
	default:
		return ""
	}
}

func isNetworkCommand(name string) bool {
	switch name {
	case "curl", "wget", "nc", "netcat", "ncat", "ssh", "scp", "rsync", "sftp", "ftp", "telnet", "socat":
		return true
	}
	return false
}

func isDiskDestructiveCommand(name string) bool {
	if strings.HasPrefix(name, "mkfs") {
		return true
	}
	switch name {
	case "shred", "wipefs", "fdisk", "parted":
		return true
	}
	return false
}

func classifyRM(args []string) string {
	recursive, force := false, false
	for _, a := range args {
		if a == "--" {
			break
		}
		if strings.HasPrefix(a, "--") {
			recursive = recursive || a == flagRecursive
			force = force || a == flagForce
			continue
		}
		if strings.HasPrefix(a, "-") {
			recursive = recursive || strings.ContainsAny(a[1:], "rR")
			force = force || strings.ContainsRune(a[1:], 'f')
		}
	}
	if recursive && force {
		return CardRiskHigh
	}
	return ""
}

func classifyDD(args []string) string {
	for _, a := range args {
		if strings.HasPrefix(strings.ToLower(a), "if=") {
			return CardRiskHigh
		}
	}
	return ""
}

func classifyChmod(args []string) string {
	recursive, world := false, false
	for _, a := range args {
		if a == "-R" || a == flagRecursive {
			recursive = true
		}
		if a == "777" || a == "0777" || a == "a+rwx" {
			world = true
		}
	}
	if recursive && world || world {
		return CardRiskHigh
	}
	return ""
}

func classifyChown(args []string) string {
	for _, a := range args {
		if a == "-R" || a == flagRecursive {
			return CardRiskHigh
		}
	}
	return ""
}

func classifyGit(args []string) string {
	if len(args) == 0 {
		return ""
	}
	rest := args[1:]
	switch args[0] {
	case "reset":
		return riskIfArg(rest, func(a string) bool { return a == "--hard" })
	case "push":
		return riskIfArg(rest, func(a string) bool {
			return a == flagForce || a == "-f" || a == "--force-with-lease"
		})
	case "clean":
		return riskIfArg(rest, func(a string) bool {
			return a == flagForce || (strings.HasPrefix(a, "-") && !strings.HasPrefix(a, "--") && strings.ContainsRune(a[1:], 'f'))
		})
	}
	return ""
}

func riskIfArg(args []string, match func(string) bool) string {
	for _, a := range args {
		if match(a) {
			return CardRiskHigh
		}
	}
	return ""
}

func isMutatingCommand(name string, args []string) bool {
	switch name {
	case "cp", "mv", "touch", "mkdir", "tee", "ln", "install", "rm", "chmod", "chown", "truncate":
		return true
	case "sed":
		for _, a := range args {
			if a == "-i" || strings.HasPrefix(a, "-i") || a == "--in-place" {
				return true
			}
		}
	}
	return false
}

func hasOutsideWorkspacePrefix(norm string) bool {
	prefixes := [...]string{
		"/etc", "/usr", "/bin", "/sbin", "/lib", "/boot", "/dev", "/proc", "/sys", "/root", "/var", "/opt",
	}
	for _, prefix := range prefixes {
		if norm == prefix || strings.HasPrefix(norm, prefix+"/") {
			return true
		}
	}
	return false
}

func classifyPathRisk(raw string) string {
	p := unquoteToken(strings.TrimSpace(raw))
	if p == "" {
		return ""
	}
	if isHighRiskPath(p) {
		return CardRiskHigh
	}
	base := path.Base(p)
	if strings.HasPrefix(base, ".") && base != "." && base != ".." {
		return CardRiskMedium
	}
	return ""
}

func isHighRiskPath(p string) bool {
	norm := strings.ReplaceAll(p, "\\", "/")
	if norm == "~" || strings.HasPrefix(norm, "~/") {
		return true
	}
	if strings.Contains(norm, ".git/hooks") || strings.Contains(norm, "/.ssh/") || strings.HasPrefix(norm, ".ssh/") || norm == ".ssh" {
		return true
	}
	return hasDotDotSegment(norm) || hasOutsideWorkspacePrefix(norm)
}

func hasDotDotSegment(p string) bool {
	return p == ".." || strings.HasPrefix(p, "../") || strings.HasSuffix(p, "/..") || strings.Contains(p, "/../")
}

func unquoteToken(tok string) string {
	if len(tok) >= 2 && ((tok[0] == '"' && tok[len(tok)-1] == '"') || (tok[0] == '\'' && tok[len(tok)-1] == '\'')) {
		return tok[1 : len(tok)-1]
	}
	return tok
}
