package uiactions

import (
	"context"
	"encoding/json"
	"errors"
	"flag"
	"os"
	"strings"
	"testing"
)

// The vectors core/crates/uiactions reads: which field names are secrets and what
// this host makes of a value for a field.
var _ = flag.Bool("update-ui-parity", false, "rewrite the ui action vectors the Rust port reads")

const rustParityFile = "../../core/crates/uiactions/testdata/parity.json"

type parityValue struct {
	Field string `json:"field"`
	// Raw is the JSON the agent sent.
	Raw   json.RawMessage `json:"raw"`
	Value string          `json:"value"`
	Code  Code            `json:"code"`
}

type parityNames struct {
	Name   string `json:"name"`
	Secret bool   `json:"secret"`
}

type rustParity struct {
	Names  []parityNames `json:"names"`
	Values []parityValue `json:"values"`
}

// The names, fields and values the vectors are made from.
const rustCasesFile = "testdata/rust_cases.json"

type rustCases struct {
	Names  []string `json:"names"`
	Fields []Field  `json:"fields"`
	// Values are the JSON an agent sends.
	Values []string `json:"values"`
}

func parityOf(t *testing.T, field *Field, raw string) parityValue {
	t.Helper()
	var sent any
	decoder := json.NewDecoder(strings.NewReader(raw))
	decoder.UseNumber()
	if err := decoder.Decode(&sent); err != nil {
		t.Fatal(err)
	}
	out := parityValue{Field: field.Name, Raw: json.RawMessage(raw)}
	value, _, err := normalize(field, sent)
	if err == nil {
		err = checkValue(context.Background(), field, "w", value)
	}
	var refused *Error
	switch {
	case errors.As(err, &refused):
		out.Code = refused.Code
	case err != nil:
		t.Fatal(err)
	default:
		out.Value = value
	}
	return out
}

func TestVectorsForTheRustPortAreCurrent(t *testing.T) {
	t.Parallel()
	raw, err := os.ReadFile(rustCasesFile)
	if err != nil {
		t.Fatal(err)
	}
	var cases rustCases
	if decodeErr := json.Unmarshal(raw, &cases); decodeErr != nil {
		t.Fatal(decodeErr)
	}
	var got rustParity
	for _, name := range cases.Names {
		got.Names = append(got.Names, parityNames{Name: name, Secret: IsSecretName(name)})
	}
	for i := range cases.Fields {
		for _, value := range cases.Values {
			got.Values = append(got.Values, parityOf(t, &cases.Fields[i], value))
		}
	}
	encoded, err := json.Marshal(got)
	if err != nil {
		t.Fatal(err)
	}
	encoded = append(encoded, '\n')
	if set := flag.Lookup("update-ui-parity"); set != nil && set.Value.String() == "true" {
		if writeErr := os.WriteFile(rustParityFile, encoded, 0o600); writeErr != nil {
			t.Fatal(writeErr)
		}
		return
	}
	want, err := os.ReadFile(rustParityFile)
	if err != nil {
		t.Fatal(err)
	}
	if string(want) != string(encoded) {
		t.Fatal("the vectors the Rust port reads are stale: run this test with -update-ui-parity")
	}
}
