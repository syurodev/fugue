package sealing

import (
	"bytes"
	"encoding/hex"
	"encoding/json"
	"flag"
	"os"
	"testing"
)

// rustParityFile is read by the Rust port (core/crates/vault). Every expected
// value in it is what this package does.
const rustParityFile = "../../core/crates/vault/testdata/payloads.json"

var _ = flag.Bool("update", false, "rewrite the vectors the Rust port reads")

type rustPayloadVector struct {
	RecordType string `json:"record_type"`
	SessionID  string `json:"session_id"`
	PayloadID  string `json:"payload_id"`
	Kind       string `json:"kind"`
	KeyID      string `json:"key_id"`
	Nonce      string `json:"nonce"`
	Plaintext  string `json:"plaintext"`
	Sealed     string `json:"sealed"`
}

type rustParity struct {
	Key      string              `json:"key"`
	Payloads []rustPayloadVector `json:"payloads"`
}

func generateRustParity(t *testing.T) []byte {
	t.Helper()
	key := bytes.Repeat([]byte{1}, 32)
	nonce := bytes.Repeat([]byte{2}, 24)
	vectors := []rustPayloadVector{
		{RecordType: "exec.payload", SessionID: "sess", PayloadID: "id", Kind: "message", KeyID: "v1", Plaintext: "protected payload"},
		{RecordType: "team.spec", SessionID: "nhóm:1", PayloadID: "việc:2:3", Kind: "spec", KeyID: "v1", Plaintext: "<&> 🔑"},
		{RecordType: "vendor.payload", SessionID: "", PayloadID: "", Kind: "", KeyID: "v1", Plaintext: ""},
	}
	for i := range vectors {
		v := &vectors[i]
		sealed, err := SealPayload(bytes.NewReader(nonce), v.RecordType, v.SessionID, v.PayloadID, v.Kind, v.KeyID, key, []byte(v.Plaintext))
		if err != nil {
			t.Fatal(err)
		}
		opened, err := OpenPayload(v.RecordType, v.SessionID, v.PayloadID, v.Kind, v.KeyID, key, sealed)
		if err != nil || string(opened) != v.Plaintext {
			t.Fatalf("the package does not open its own vector: %v", err)
		}
		v.Nonce, v.Sealed = hex.EncodeToString(nonce), string(sealed)
	}
	encoded, err := json.MarshalIndent(rustParity{Key: hex.EncodeToString(key), Payloads: vectors}, "", " ")
	if err != nil {
		t.Fatal(err)
	}
	return append(encoded, '\n')
}

// Regenerate with -update; the Go core is frozen, so a difference here means the
// vectors were edited.
func TestSealingVectorsForTheRustPortAreCurrent(t *testing.T) {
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
		t.Fatal("stale vectors, run `go tool task test-pkg PKG='./internal/sealing/ -update' RUN=RustPort`")
	}
}
