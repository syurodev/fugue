package apiclient

import (
	"bytes"
	"errors"
	"fmt"
	"io"
	"regexp"
	"strconv"

	"go.yaml.in/yaml/v3"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// FileIssue describes a broken or incompatible file under .fugue/api/.
// Line is 1-based when known, or 0 otherwise.
type FileIssue struct {
	Path    string
	Line    int
	Code    errcode.Code
	Message string
}

// ParseError carries a coded error together with a 1-based line number when
// available.
type ParseError struct {
	err  *errcode.Error
	line int
}

// Error implements error.
func (e *ParseError) Error() string {
	if e.line > 0 {
		return fmt.Sprintf("line %d: %s", e.line, e.err.Error())
	}
	return e.err.Error()
}

// Unwrap exposes the coded error to errors.As and errcode.CodeOf.
func (e *ParseError) Unwrap() error { return e.err }

// Line returns the 1-based source line of the failure, or 0 if unknown.
func (e *ParseError) Line() int { return e.line }

func newParseError(code errcode.Code, line int, msg string) *ParseError {
	return &ParseError{err: errcode.New(code, msg), line: line}
}

var (
	unknownFieldRe = regexp.MustCompile(`line (\d+): field ([^ ]+) not found in type`)
	yamlLineRe     = regexp.MustCompile(`line (\d+):`)
)

// requestWire is the strict YAML wire representation of Request. Target is kept
// as a raw yaml.Node so protocol dispatch can decode it into the matching
// concrete Target type.
type requestWire struct {
	Schema      int           `yaml:"schema"`
	ID          string        `yaml:"id"`
	Name        string        `yaml:"name"`
	Description string        `yaml:"description,omitempty"`
	Protocol    string        `yaml:"protocol"`
	Target      yaml.Node     `yaml:"target,omitempty"`
	Auth        *Auth         `yaml:"auth,omitempty"`
	Extract     []ExtractRule `yaml:"extract,omitempty"`
	Assert      []AssertRule  `yaml:"assert,omitempty"`
	Variables   []Variable    `yaml:"variables,omitempty"`
}

// ParseRequest parses and validates a *.request.yaml document strictly.
func ParseRequest(raw []byte) (Request, error) {
	doc, err := parseSafeYAMLDocument(raw)
	if err != nil {
		return Request{}, err
	}
	if err := checkSchemaNode(doc); err != nil {
		return Request{}, err
	}
	var wire requestWire
	if err := decodeStrictNode(doc, &wire); err != nil {
		return Request{}, err
	}
	if wire.Schema == 0 {
		wire.Schema = CurrentSchemaVersion
	}
	if wire.Protocol != ProtocolHTTP {
		return Request{}, newParseError(
			errcode.APIClientUnsupportedProtocol,
			findFieldLine(doc, "protocol"),
			fmt.Sprintf("protocol %q is not supported yet", wire.Protocol),
		)
	}
	var target Target
	if wire.Target.Kind != 0 {
		var httpTarget HTTPTarget
		if err := decodeStrictNode(&wire.Target, &httpTarget); err != nil {
			return Request{}, err
		}
		target = httpTarget
	} else {
		target = HTTPTarget{}
	}
	req := Request{
		Schema:      wire.Schema,
		ID:          wire.ID,
		Name:        wire.Name,
		Description: wire.Description,
		Protocol:    wire.Protocol,
		Target:      target,
		Auth:        wire.Auth,
		Extract:     wire.Extract,
		Assert:      wire.Assert,
		Variables:   wire.Variables,
	}
	if err := ValidateRequest(&req); err != nil {
		return Request{}, err
	}
	return req, nil
}

// ParseFolder parses and validates a collection.yaml document strictly.
func ParseFolder(raw []byte) (Folder, error) {
	doc, err := parseSafeYAMLDocument(raw)
	if err != nil {
		return Folder{}, err
	}
	if err := checkSchemaNode(doc); err != nil {
		return Folder{}, err
	}
	var f Folder
	if err := decodeStrictNode(doc, &f); err != nil {
		return Folder{}, err
	}
	if f.Schema == 0 {
		f.Schema = CurrentSchemaVersion
	}
	if err := ValidateFolder(&f); err != nil {
		return Folder{}, err
	}
	return f, nil
}

// ParseEnvironment parses and validates an environment YAML document strictly.
func ParseEnvironment(raw []byte) (Environment, error) {
	doc, err := parseSafeYAMLDocument(raw)
	if err != nil {
		return Environment{}, err
	}
	if err := checkSchemaNode(doc); err != nil {
		return Environment{}, err
	}
	var env Environment
	if err := decodeStrictNode(doc, &env); err != nil {
		return Environment{}, err
	}
	if env.Schema == 0 {
		env.Schema = CurrentSchemaVersion
	}
	if err := ValidateEnvironment(&env); err != nil {
		return Environment{}, err
	}
	return env, nil
}

// MarshalRequest encodes a Request to YAML preserving all fields.
func MarshalRequest(req *Request) ([]byte, error) {
	if req == nil {
		return nil, errcode.New(errcode.APIClientInvalid, "request is required")
	}
	schema := req.Schema
	if schema == 0 {
		schema = CurrentSchemaVersion
	}
	var targetNode yaml.Node
	switch t := req.Target.(type) {
	case HTTPTarget:
		if err := targetNode.Encode(t); err != nil {
			return nil, errcode.Wrap(errcode.APIClientInvalid, "encode http target", err)
		}
	case *HTTPTarget:
		if t != nil {
			if err := targetNode.Encode(*t); err != nil {
				return nil, errcode.Wrap(errcode.APIClientInvalid, "encode http target", err)
			}
		}
	case nil:
		// leave empty
	default:
		return nil, errcode.New(errcode.APIClientUnsupportedProtocol, fmt.Sprintf("protocol %q is not supported yet", req.Protocol))
	}
	wire := requestWire{
		Schema:      schema,
		ID:          req.ID,
		Name:        req.Name,
		Description: req.Description,
		Protocol:    req.Protocol,
		Target:      targetNode,
		Auth:        req.Auth,
		Extract:     req.Extract,
		Assert:      req.Assert,
		Variables:   req.Variables,
	}
	return marshalYAML(wire)
}

// MarshalFolder encodes a Folder to YAML preserving all fields.
func MarshalFolder(f *Folder) ([]byte, error) {
	if f == nil {
		return nil, errcode.New(errcode.APIClientInvalid, "folder is required")
	}
	out := *f
	if out.Schema == 0 {
		out.Schema = CurrentSchemaVersion
	}
	return marshalYAML(out)
}

// MarshalEnvironment encodes an Environment to YAML preserving all fields,
// including origins.
func MarshalEnvironment(env *Environment) ([]byte, error) {
	if env == nil {
		return nil, errcode.New(errcode.APIClientInvalid, "environment is required")
	}
	out := *env
	if out.Schema == 0 {
		out.Schema = CurrentSchemaVersion
	}
	return marshalYAML(out)
}

func marshalYAML(v any) ([]byte, error) {
	var buf bytes.Buffer
	enc := yaml.NewEncoder(&buf)
	enc.SetIndent(2)
	if err := enc.Encode(v); err != nil {
		return nil, errcode.Wrap(errcode.APIClientInvalid, "encode yaml", err)
	}
	if err := enc.Close(); err != nil {
		return nil, errcode.Wrap(errcode.APIClientInvalid, "close yaml encoder", err)
	}
	if buf.Len() > MaxFileBytes {
		return nil, errcode.New(errcode.APIClientLimitExceeded, "encoded yaml exceeds the 1 MiB limit")
	}
	return buf.Bytes(), nil
}

// parseSafeYAMLDocument parses raw YAML bytes into a single yaml.Node tree,
// enforcing size and alias-bomb caps before any struct decoding occurs.
func parseSafeYAMLDocument(raw []byte) (*yaml.Node, error) {
	if len(raw) > MaxFileBytes {
		return nil, newParseError(errcode.APIClientLimitExceeded, 0, "file exceeds the 1 MiB limit")
	}
	if len(bytes.TrimSpace(raw)) == 0 {
		return nil, newParseError(errcode.APIClientInvalid, 1, "YAML document is empty")
	}
	var root yaml.Node
	dec := yaml.NewDecoder(bytes.NewReader(raw))
	if err := dec.Decode(&root); err != nil {
		if errors.Is(err, io.EOF) {
			return nil, newParseError(errcode.APIClientInvalid, 1, "YAML document is empty")
		}
		return nil, formatYAMLError(err)
	}
	var extra yaml.Node
	if err := dec.Decode(&extra); err == nil {
		return nil, newParseError(errcode.APIClientInvalid, extra.Line, "only a single YAML document is allowed")
	} else if !errors.Is(err, io.EOF) {
		return nil, formatYAMLError(err)
	}
	if err := checkAliasLimits(&root); err != nil {
		return nil, err
	}
	if root.Kind == yaml.DocumentNode && len(root.Content) > 0 {
		doc := root.Content[0]
		if doc.Kind != yaml.MappingNode {
			return nil, newParseError(errcode.APIClientInvalid, doc.Line, "top-level YAML value must be a mapping")
		}
		return doc, nil
	}
	return nil, newParseError(errcode.APIClientInvalid, 1, "top-level YAML value must be a mapping")
}

type aliasGuard struct {
	rawNodes      int
	aliases       int
	expandedNodes int
}

func checkAliasLimits(root *yaml.Node) error {
	g := &aliasGuard{}
	if err := g.walkRaw(root); err != nil {
		return err
	}
	if err := g.walkExpanded(root, 0); err != nil {
		return err
	}
	return nil
}

func (g *aliasGuard) walkRaw(n *yaml.Node) error {
	if n == nil {
		return nil
	}
	g.rawNodes++
	if g.rawNodes > MaxYAMLNodes {
		return newParseError(errcode.APIClientAliasBomb, n.Line, "YAML document exceeds the maximum node count")
	}
	if n.Kind == yaml.AliasNode {
		g.aliases++
		if g.aliases > MaxYAMLAliases {
			return newParseError(errcode.APIClientAliasBomb, n.Line, "YAML document exceeds the maximum alias count")
		}
		return nil
	}
	for _, child := range n.Content {
		if err := g.walkRaw(child); err != nil {
			return err
		}
	}
	return nil
}

func (g *aliasGuard) walkExpanded(n *yaml.Node, aliasDepth int) error {
	if n == nil {
		return nil
	}
	g.expandedNodes++
	if g.expandedNodes > MaxYAMLExpandedNodes {
		return newParseError(errcode.APIClientAliasBomb, n.Line, "YAML document exceeds the maximum expanded node count")
	}
	if n.Kind == yaml.AliasNode {
		if aliasDepth+1 > MaxYAMLAliasDepth {
			return newParseError(errcode.APIClientAliasBomb, n.Line, "YAML document exceeds the maximum alias nesting depth")
		}
		if n.Alias == nil {
			return nil
		}
		return g.walkExpanded(n.Alias, aliasDepth+1)
	}
	for _, child := range n.Content {
		if err := g.walkExpanded(child, aliasDepth); err != nil {
			return err
		}
	}
	return nil
}

func checkSchemaNode(doc *yaml.Node) error {
	if doc == nil || doc.Kind != yaml.MappingNode {
		return nil
	}
	for i := 0; i+1 < len(doc.Content); i += 2 {
		k, v := doc.Content[i], doc.Content[i+1]
		if k.Value != "schema" {
			continue
		}
		if v.Kind != yaml.ScalarNode || v.Tag != "!!int" {
			return newParseError(errcode.APIClientInvalid, v.Line, "schema must be an integer")
		}
		ver, err := strconv.Atoi(v.Value)
		if err != nil {
			return newParseError(errcode.APIClientInvalid, v.Line, "schema must be a valid integer")
		}
		if ver > CurrentSchemaVersion {
			return newParseError(
				errcode.APIClientUnsupportedSchema,
				v.Line,
				fmt.Sprintf("schema version %d is newer than supported version %d; update Fugue to open this file", ver, CurrentSchemaVersion),
			)
		}
		if ver < 1 {
			return newParseError(errcode.APIClientInvalid, v.Line, "schema version must be >= 1")
		}
	}
	return nil
}

func findFieldLine(doc *yaml.Node, field string) int {
	if doc == nil || doc.Kind != yaml.MappingNode {
		return 0
	}
	for i := 0; i+1 < len(doc.Content); i += 2 {
		if doc.Content[i].Value == field {
			return doc.Content[i].Line
		}
	}
	return doc.Line
}

func decodeStrictNode(node *yaml.Node, out any) error {
	var buf bytes.Buffer
	enc := yaml.NewEncoder(&buf)
	if err := enc.Encode(node); err != nil {
		return newParseError(errcode.APIClientInvalid, node.Line, "invalid YAML structure")
	}
	if err := enc.Close(); err != nil {
		return newParseError(errcode.APIClientInvalid, node.Line, "invalid YAML structure")
	}
	dec := yaml.NewDecoder(bytes.NewReader(buf.Bytes()))
	dec.KnownFields(true)
	if err := dec.Decode(out); err != nil && !errors.Is(err, io.EOF) {
		return formatDecodeError(err, node)
	}
	return nil
}

func formatYAMLError(err error) *ParseError {
	msg := err.Error()
	line := 0
	if m := yamlLineRe.FindStringSubmatch(msg); len(m) == 2 {
		if parsed, perr := strconv.Atoi(m[1]); perr == nil {
			line = parsed
		}
	}
	// Never echo raw YAML values back in syntax errors.
	return newParseError(errcode.APIClientInvalid, line, "invalid YAML syntax")
}

func formatDecodeError(err error, node *yaml.Node) *ParseError {
	var te *yaml.TypeError
	if !errors.As(err, &te) || len(te.Errors) == 0 {
		return formatYAMLError(err)
	}
	first := te.Errors[0]
	if m := unknownFieldRe.FindStringSubmatch(first); len(m) == 3 {
		subLine, perr := strconv.Atoi(m[1])
		if perr != nil {
			subLine = 0
		}
		field := m[2]
		line := findNestedFieldLine(node, field)
		if line == 0 {
			line = subLine
		}
		return newParseError(errcode.APIClientUnknownField, line, fmt.Sprintf("unknown field %q at line %d", field, line))
	}
	line := node.Line
	if m := yamlLineRe.FindStringSubmatch(first); len(m) == 2 && node.Line <= 1 {
		if parsed, perr := strconv.Atoi(m[1]); perr == nil {
			line = parsed
		}
	}
	return newParseError(errcode.APIClientInvalid, line, "invalid field type or value")
}

func findNestedFieldLine(node *yaml.Node, field string) int {
	if node == nil {
		return 0
	}
	if node.Kind != yaml.MappingNode {
		for _, child := range node.Content {
			if line := findNestedFieldLine(child, field); line > 0 {
				return line
			}
		}
		return 0
	}
	for i := 0; i+1 < len(node.Content); i += 2 {
		if node.Content[i].Value == field {
			return node.Content[i].Line
		}
		if line := findNestedFieldLine(node.Content[i+1], field); line > 0 {
			return line
		}
	}
	return 0
}
