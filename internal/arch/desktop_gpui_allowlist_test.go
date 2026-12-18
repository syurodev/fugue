package arch

import (
	"regexp"
	"slices"
	"strings"
	"unicode"
)

// The GPUI allowlist may only hold methods the Electron allowlist also holds, with the same call
// kind (FUG-391). Electron's table was reviewed for each screen it serves, and the GPUI client's
// rows must not reach further. Both tables are read as text: neither toolchain runs.

const (
	gpuiAllowlistFile     = gpuiCratesDir + gpuiHostlink + "/src/allowlist.rs"
	electronAllowlistFile = "desktop/src/shared/allowlist.ts"
	allowUnary            = "unary"
	allowStream           = "stream"
)

var (
	// A path constant, for example: pub const HOST_STATUS: &str = "/fugue.host.v1.HostService/HostStatus";.
	gpuiPathConst = regexp.MustCompile(`(?m)^\s*(?:pub\s+)?const\s+([A-Z][A-Z0-9_]*)\s*:\s*&(?:'static\s+)?str\s*=\s*"([^"]+)"\s*;`)
	// A row, for example: row(HOST_STATUS, CallKind::Unary, 16),.
	gpuiRow = regexp.MustCompile(`^\s*row\(\s*([A-Z][A-Z0-9_]*)\s*,\s*CallKind::(Unary|ServerStream)\s*,\s*[^,()]+\)\s*,\s*(?://.*)?$`)
	// An import of a service, for example: import { HostService } from "../gen/fugue/host/v1/host_pb";.
	electronImport = regexp.MustCompile(`import\s*\{\s*(\w+)\s*\}\s*from\s*"\.\./gen/((?:[a-z0-9_]+/)+)[a-z0-9_]+_pb"`)
	// A rule, for example: rule(HostService.method.hostStatus, "unary", 16),.
	electronRule = regexp.MustCompile(`^\s*rule\(\s*(\w+)\.method\.(\w+)\s*,\s*"(unary|stream)"\s*,`)
)

// allowRow is one method of an allowlist: its path and its kind, "unary" or "stream".
type allowRow struct{ path, kind string }

// blockLines returns the lines after the line holding start, up to the first line that is exactly end.
func blockLines(src, start, end string) ([]string, bool) {
	lines := strings.Split(src, "\n")
	from := slices.IndexFunc(lines, func(l string) bool { return strings.Contains(l, start) })
	if from < 0 {
		return nil, false
	}
	for i := from + 1; i < len(lines); i++ {
		if strings.TrimSpace(lines[i]) == end {
			return lines[from+1 : i], true
		}
	}
	return nil, false
}

func isBlankOrComment(line string) bool {
	t := strings.TrimSpace(line)
	return t == "" || strings.HasPrefix(t, "//")
}

// parseGPUIAllowlist reads the ROWS table of the Rust allowlist. A line in the table it cannot read is
// a problem, so a row written another way cannot slip past the check.
func parseGPUIAllowlist(src string) (rows []allowRow, problems []string) {
	paths := map[string]string{}
	for _, m := range gpuiPathConst.FindAllStringSubmatch(src, -1) {
		paths[m[1]] = m[2]
	}
	block, ok := blockLines(src, "pub const ROWS", "];")
	if !ok {
		return nil, []string{gpuiAllowlistFile + ": no `pub const ROWS` table ending in `];`"}
	}
	for _, line := range block {
		if isBlankOrComment(line) {
			continue
		}
		m := gpuiRow.FindStringSubmatch(line)
		if m == nil {
			problems = append(problems, gpuiAllowlistFile+": cannot read the row "+strings.TrimSpace(line)+"; write one row(PATH, CallKind::..., bytes) per line")
			continue
		}
		path, known := paths[m[1]]
		if !known {
			problems = append(problems, gpuiAllowlistFile+": the row for "+m[1]+" has no path constant")
			continue
		}
		kind := allowUnary
		if m[2] == "ServerStream" {
			kind = allowStream
		}
		rows = append(rows, allowRow{path, kind})
	}
	return rows, problems
}

// parseElectronAllowlist reads ALLOWED_RULES. A service's package comes from the directory of the
// generated file it is imported from, and a method's name is its camelCase name with a capital first.
func parseElectronAllowlist(src string) (rows []allowRow, problems []string) {
	packages := map[string]string{}
	for _, m := range electronImport.FindAllStringSubmatch(src, -1) {
		packages[m[1]] = strings.ReplaceAll(strings.Trim(m[2], "/"), "/", ".")
	}
	block, ok := blockLines(src, "export const ALLOWED_RULES", "];")
	if !ok {
		return nil, []string{electronAllowlistFile + ": no `ALLOWED_RULES` table ending in `];`"}
	}
	for _, line := range block {
		if isBlankOrComment(line) {
			continue
		}
		m := electronRule.FindStringSubmatch(line)
		if m == nil {
			problems = append(problems, electronAllowlistFile+": cannot read the rule "+strings.TrimSpace(line))
			continue
		}
		pkg, known := packages[m[1]]
		if !known {
			problems = append(problems, electronAllowlistFile+": the service "+m[1]+" is not imported from a generated file")
			continue
		}
		runes := []rune(m[2])
		runes[0] = unicode.ToUpper(runes[0])
		rows = append(rows, allowRow{"/" + pkg + "." + m[1] + "/" + string(runes), m[3]})
	}
	return rows, problems
}

// gpuiAllowlistViolations is the allowlist rule: every row of the GPUI table exists in the Electron
// table with the same kind, and both tables could be read.
func gpuiAllowlistViolations(r repo) ([]string, error) {
	gpuiSrc, err := r.read(gpuiAllowlistFile)
	if err != nil {
		return nil, err
	}
	electronSrc, err := r.read(electronAllowlistFile)
	if err != nil {
		return nil, err
	}
	mine, out := parseGPUIAllowlist(gpuiSrc)
	theirs, problems := parseElectronAllowlist(electronSrc)
	out = append(out, problems...)
	if len(mine) == 0 || len(theirs) == 0 {
		out = append(out, "an allowlist with no rows is a table that was not read")
	}
	kinds := map[string]string{}
	for _, row := range theirs {
		kinds[row.path] = row.kind
	}
	for _, row := range mine {
		kind, found := kinds[row.path]
		switch {
		case !found:
			out = append(out, gpuiAllowlistFile+": "+row.path+" is not in the Electron allowlist")
		case kind != row.kind:
			out = append(out, gpuiAllowlistFile+": "+row.path+" is "+row.kind+" here but "+kind+" in the Electron allowlist")
		}
	}
	slices.Sort(out)
	return out, nil
}
