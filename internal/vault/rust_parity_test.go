package vault

import (
	"bytes"
	"encoding/hex"
	"encoding/json"
	"flag"
	"os"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/crypto"
	"github.com/syurodev/fugue/internal/platform/errcode"
)

// rustParityFile is read by the Rust port (core/crates/vault). Every expected
// value in it is what this package does.
const rustParityFile = "../../core/crates/vault/testdata/records.json"

var _ = flag.Bool("update", false, "rewrite the vectors the Rust port reads")

type rustRecordVector struct {
	RecordType string `json:"record_type"`
	RecordID   string `json:"record_id"`
	KeyID      string `json:"key_id"`
	Nonce      string `json:"nonce"`
	Plaintext  string `json:"plaintext"`
	Sealed     string `json:"sealed"`
}

// rustRefusalVector is stored bytes and the code OpenRecord answers for them
// under testBinding.
type rustRefusalVector struct {
	Name   string `json:"name"`
	Input  []byte `json:"input"`
	Result string `json:"result"`
}

type rustParity struct {
	// Keyring and Golden are the files of testdata, carried here so that the
	// Rust port reads one file.
	Keyring  string              `json:"keyring"`
	Golden   string              `json:"golden"`
	Records  []rustRecordVector  `json:"records"`
	Refusals []rustRefusalVector `json:"refusals"`
}

func goRecord(t *testing.T, binding RecordBinding, nonce, plaintext []byte) []byte {
	t.Helper()
	key, err := hex.DecodeString(cheapDEK)
	if err != nil {
		t.Fatal(err)
	}
	envelope, err := crypto.SealWithRandom(bytes.NewReader(nonce), associatedData(binding), key, plaintext)
	if err != nil {
		t.Fatal(err)
	}
	encoded, err := json.Marshal(envelope)
	if err != nil {
		t.Fatal(err)
	}
	return encoded
}

func rustRecordVectors(t *testing.T, s *Service) []rustRecordVector {
	t.Helper()
	vectors := []rustRecordVector{
		{RecordType: testRecordType, RecordID: testRecordID, KeyID: "v1", Plaintext: "vault record body"},
		{RecordType: "<a>&", RecordID: "bản-ghi 🔑", KeyID: "k<>&\u2028", Plaintext: "ghi chú"},
	}
	nonce := bytes.Repeat([]byte{9}, 24)
	for i := range vectors {
		v := &vectors[i]
		binding := RecordBinding{RecordType: v.RecordType, RecordID: v.RecordID, KeyID: v.KeyID}
		sealed := goRecord(t, binding, nonce, []byte(v.Plaintext))
		if opened, err := s.OpenRecord(binding, sealed); err != nil || string(opened) != v.Plaintext {
			t.Fatalf("the vault does not open its own vector: %v", err)
		}
		v.Nonce, v.Sealed = hex.EncodeToString(nonce), string(sealed)
	}
	return vectors
}

func rustRefusalVectors(t *testing.T, s *Service) []rustRefusalVector {
	t.Helper()
	nonce := bytes.Repeat([]byte{9}, 24)
	valid := string(goRecord(t, testBinding(), nonce, []byte("body")))
	other := testBinding()
	other.RecordID = "sess-2"
	vectors := []rustRefusalVector{
		{Name: "valid", Input: []byte(valid)},
		{Name: "no bytes", Input: []byte{}},
		{Name: "not json", Input: []byte("not json")},
		{Name: "empty object", Input: []byte("{}")},
		{Name: "null", Input: []byte("null")},
		{Name: "another version", Input: []byte(strings.Replace(valid, `"version":2`, `"version":3`, 1))},
		{Name: "another key id", Input: []byte(strings.Replace(valid, `"key_id":"v1"`, `"key_id":"v2"`, 1))},
		{Name: "trailing data", Input: []byte(valid + "x")},
		{Name: "another record", Input: goRecord(t, other, nonce, []byte("body"))},
		{Name: "empty body", Input: goRecord(t, testBinding(), nonce, nil)},
	}
	for i := range vectors {
		vectors[i].Result = "ok"
		if _, err := s.OpenRecord(testBinding(), vectors[i].Input); err != nil {
			vectors[i].Result = string(errcode.CodeOf(err))
		}
	}
	return vectors
}

func generateRustParity(t *testing.T) []byte {
	t.Helper()
	keyring, err := os.ReadFile("testdata/keyring-cheap.json")
	if err != nil {
		t.Fatal(err)
	}
	golden, err := os.ReadFile("testdata/record-golden.json")
	if err != nil {
		t.Fatal(err)
	}
	s := unlocked(t)
	encoded, err := json.MarshalIndent(rustParity{
		Keyring: string(keyring), Golden: string(bytes.TrimSpace(golden)),
		Records: rustRecordVectors(t, s), Refusals: rustRefusalVectors(t, s),
	}, "", " ")
	if err != nil {
		t.Fatal(err)
	}
	return append(encoded, '\n')
}

// Regenerate with -update; the Go core is frozen, so a difference here means the
// vectors were edited.
func TestVaultVectorsForTheRustPortAreCurrent(t *testing.T) {
	t.Parallel()
	got := generateRustParity(t)
	if f := flag.Lookup("update"); f != nil && f.Value.String() == "true" {
		if err := os.WriteFile(rustParityFile, got, 0o600); err != nil {
			t.Fatal(err)
		}
	}
	want, err := os.ReadFile(rustParityFile)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(got, want) {
		t.Fatal("stale vectors, run `go tool task test-pkg PKG='./internal/vault/ -update' RUN=RustPort`")
	}
}
