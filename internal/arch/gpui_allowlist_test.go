package arch

import (
	"regexp"
	"slices"
	"strings"
)

// The GPUI allowlist may only name methods the proto files declare, with the call kind the proto
// gives them (FUG-407; it replaces the FUG-391 rule that compared it with the Electron table, which
// froze with desktop/). A row for a method that does not exist, or called as unary when the proto
// streams it, can only fail at run time. Both sides are read as text: no toolchain runs, and any
// service in proto/ is accepted, so a new row needs no change here.

const (
	gpuiAllowlistFile = gpuiCratesDir + gpuiHostlink + "/src/allowlist.rs"
	allowUnary        = "unary"
	allowStream       = "stream"
	allowOther        = "client-streaming or bidirectional"
)

var (
	// A path constant, for example: pub const HOST_STATUS: &str = "/fugue.host.v1.HostService/HostStatus";.
	gpuiPathConst = regexp.MustCompile(`(?m)^\s*(?:pub\s+)?const\s+([A-Z][A-Z0-9_]*)\s*:\s*&(?:'static\s+)?str\s*=\s*"([^"]+)"\s*;`)
	// A row, for example: row(HOST_STATUS, CallKind::Unary, 16),.
	gpuiRow = regexp.MustCompile(`^\s*row\(\s*([A-Z][A-Z0-9_]*)\s*,\s*CallKind::(Unary|ServerStream)\s*,\s*[^,()]+\)\s*,\s*(?://.*)?$`)
	// Comments of a .proto file.
	protoComment = regexp.MustCompile(`(?s)/\*.*?\*/|//[^\n]*`)
	// The package line, a service header or an rpc, for example: rpc Subscribe(Req) returns (stream Res);.
	protoDecl = regexp.MustCompile(`\bpackage\s+([\w.]+)\s*;|\bservice\s+(\w+)\s*\{|\brpc\s+(\w+)\s*\(\s*(stream\s+)?[\w.]+\s*\)\s*returns\s*\(\s*(stream\s+)?[\w.]+\s*\)`)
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

// parseProtoMethods reads every rpc of one .proto file as "/<package>.<Service>/<Method>" with its
// call kind. A file without a package or an rpc outside a service reads as nothing.
func parseProtoMethods(src string) map[string]string {
	methods := map[string]string{}
	pkg, service := "", ""
	for _, m := range protoDecl.FindAllStringSubmatch(protoComment.ReplaceAllString(src, ""), -1) {
		switch {
		case m[1] != "":
			pkg = m[1]
		case m[2] != "":
			service = m[2]
		case pkg != "" && service != "":
			kind := allowUnary
			switch {
			case m[4] != "":
				kind = allowOther
			case m[5] != "":
				kind = allowStream
			}
			methods["/"+pkg+"."+service+"/"+m[3]] = kind
		}
	}
	return methods
}

// gpuiAllowlistViolations is the allowlist rule: every row of the GPUI table names a method the proto
// files declare, with the call kind the proto gives it, and the table could be read.
func gpuiAllowlistViolations(r repo) ([]string, error) {
	src, err := r.read(gpuiAllowlistFile)
	if err != nil {
		return nil, err
	}
	rows, out := parseGPUIAllowlist(src)
	files, err := r.files(".proto")
	if err != nil {
		return nil, err
	}
	methods := map[string]string{}
	for _, f := range files {
		if !strings.HasPrefix(f, "proto/") {
			continue
		}
		text, err := r.read(f)
		if err != nil {
			return nil, err
		}
		for path, kind := range parseProtoMethods(text) {
			methods[path] = kind
		}
	}
	if len(rows) == 0 || len(methods) == 0 {
		out = append(out, "an allowlist or a proto tree with no methods is a table that was not read")
	}
	for _, row := range rows {
		kind, found := methods[row.path]
		switch {
		case !found:
			out = append(out, gpuiAllowlistFile+": "+row.path+" is not a method declared in proto/")
		case kind != row.kind:
			out = append(out, gpuiAllowlistFile+": "+row.path+" is "+row.kind+" here but "+kind+" in proto/")
		}
	}
	slices.Sort(out)
	return out, nil
}
