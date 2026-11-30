package app

import (
	"encoding/json"
	"regexp"
	"testing"
)

var mcpToolNamePattern = regexp.MustCompile(`^[a-zA-Z0-9_-]{1,64}$`)

// TestServedFugueToolsFitTheNamingAndSchemaRulesOfClaudesToolList pins the
// FUG-132 finding that the fugue bridge's tools/list answer never gives
// Claude's deferred tool search a malformed entry: every served tool, for each
// role, has a legal qualified name (mcp__fugue__ plus name within 64 bytes), a
// description, and an input schema whose root is an object without a
// top-level combinator the model API rejects.
func TestServedFugueToolsFitTheNamingAndSchemaRulesOfClaudesToolList(t *testing.T) {
	t.Parallel()
	const qualifiedPrefix = "mcp__" + "fugue" + "__"
	f := newVendorServiceFixtureWith(t, nil)
	tools, err := f.rt.SessionTools()
	if err != nil {
		t.Fatal(err)
	}
	session := f.start(t, "shape-1")
	for _, role := range []string{roleLead, roleWorker, vendorSessionRole} {
		token, mintErr := tools.tokens.mint(session.ID, role)
		if mintErr != nil {
			t.Fatal(mintErr)
		}
		binding, attachErr := tools.Attach(token.Reveal())
		if attachErr != nil {
			t.Fatal(attachErr)
		}
		views, listErr := tools.List(t.Context(), binding)
		if listErr != nil {
			t.Fatal(listErr)
		}
		for i := range views {
			assertToolViewShape(t, role, qualifiedPrefix, &views[i])
		}
	}
}

func assertToolViewShape(t *testing.T, role, prefix string, view *FugueToolView) {
	t.Helper()
	if !mcpToolNamePattern.MatchString(view.Name) || len(prefix+view.Name) > 64 {
		t.Errorf("role %s: tool name %q is not a legal qualified Claude tool name", role, view.Name)
	}
	if view.Description == "" {
		t.Errorf("role %s: tool %q has no description", role, view.Name)
	}
	if len(view.InputSchema) == 0 {
		return // the bridge answers {"type":"object"} for a tool without a schema
	}
	var schema map[string]json.RawMessage
	if err := json.Unmarshal(view.InputSchema, &schema); err != nil {
		t.Errorf("role %s: tool %q schema is not a JSON object: %v", role, view.Name, err)
		return
	}
	if string(schema["type"]) != `"object"` {
		t.Errorf("role %s: tool %q schema root type = %s, want object", role, view.Name, schema["type"])
	}
	for _, banned := range []string{"oneOf", "anyOf", "allOf", "not", "enum"} {
		if _, found := schema[banned]; found {
			t.Errorf("role %s: tool %q schema has a top-level %s", role, view.Name, banned)
		}
	}
}
