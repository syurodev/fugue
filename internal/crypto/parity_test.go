package crypto

import (
	"bytes"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"flag"
	"io"
	"os"
	"strconv"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// parityFile is read by the Rust port (core/crates/crypto). Every expected value
// in it is what this package does.
const parityFile = "../../core/crates/crypto/testdata/parity.json"

// streamBytes is more of newStream than any vector reads.
const streamBytes = 256

const accepted = "ok"

// Fields of the written JSON that the edits replace.
const (
	versionName    = `"version"`
	versionField   = `"version":2`
	memoryField    = `"memory":32768`
	lanesField     = `"parallelism":1`
	keyLengthField = `"key_length":32`
	opening        = "{"
	closing        = "}"
)

type sealVector struct {
	Name       string `json:"name"`
	RecordType string `json:"record_type"`
	RecordID   string `json:"record_id"`
	KeyID      string `json:"key_id"`
	// The plaintext is PlaintextLen bytes of PlaintextByte.
	PlaintextByte byte `json:"plaintext_byte"`
	PlaintextLen  int  `json:"plaintext_len"`
	// JSONTail is the end of the envelope JSON; its last bytes are the tag, which
	// covers the whole ciphertext.
	JSONLen  int    `json:"json_len"`
	JSONTail string `json:"json_tail"`
}

// The secrets are fixed test inputs. Their JSON names keep secret scanners from
// reading them as credentials.
type keyringVector struct {
	Password    string `json:"phrase"`
	JSON        string `json:"json"`
	RecoveryKey string `json:"recovery_key"`
	DataKey     string `json:"data_key"`
	NewPassword string `json:"next_phrase"`
	ChangedJSON string `json:"changed_json"`
}

type deriveVector struct {
	Password []byte    `json:"input"`
	Params   KDFParams `json:"params"`
	Key      string    `json:"key"`
}

// decodeVector is stored bytes and what this package makes of them: "ok", or the
// error code. A JSON decoding error is written as "invalid_argument", which is how
// the record readers code it; the keyring store codes it "internal".
type decodeVector struct {
	Name  string `json:"name"`
	Input []byte `json:"input"`
	// KeyID is the key ID of the associated data, when it is not testKeyID.
	KeyID  string `json:"key_id,omitempty"`
	Result string `json:"result"`
}

type parity struct {
	// OriginalKeyring is testdata/keyring.json, carried here so that the Rust
	// port reads one file.
	OriginalKeyring string         `json:"original_keyring"`
	Stream          string         `json:"stream"`
	Seal            []sealVector   `json:"seal"`
	Keyring         keyringVector  `json:"keyring"`
	Derive          []deriveVector `json:"derive"`
	Envelope        []decodeVector `json:"envelope"`
	Keyrings        []decodeVector `json:"keyrings"`
}

func resultOf(err error) string {
	if err != nil {
		return string(errcode.CodeOf(err))
	}
	return accepted
}

func sealVectors(t *testing.T) []sealVector {
	t.Helper()
	largest := MaxCiphertextBytes - 16
	cases := []sealVector{
		{Name: "plain", RecordType: testRecordType, RecordID: testRecordID, KeyID: testKeyID, PlaintextByte: 'a', PlaintextLen: 10},
		{Name: "empty", RecordType: testRecordType, RecordID: testRecordID, KeyID: testKeyID, PlaintextByte: 0, PlaintextLen: 0},
		{Name: "html escapes", RecordType: "<a>", RecordID: "&b", KeyID: "k<>&\u2028\u2029k", PlaintextByte: 0xff, PlaintextLen: 3},
		{Name: "control characters", RecordType: "t\t", RecordID: "r\n", KeyID: "\x01\b\f\n\r\t\x1f\x7f\"\\/", PlaintextByte: 1, PlaintextLen: 65},
		{Name: "unicode", RecordType: "ghi chú", RecordID: "bản-ghi", KeyID: "khoá-🔑-\ufffd", PlaintextByte: 2, PlaintextLen: 64},
		{Name: "largest", RecordType: testRecordType, RecordID: testRecordID, KeyID: strings.Repeat("<", 1024), PlaintextByte: 7, PlaintextLen: largest},
	}
	for i := range cases {
		v := &cases[i]
		ad := AssociatedData{RecordType: v.RecordType, RecordID: v.RecordID, KeyID: v.KeyID}
		envelope, err := sealV2(newStream(), ad, testKey(), bytes.Repeat([]byte{v.PlaintextByte}, v.PlaintextLen))
		if err != nil {
			t.Fatal(err)
		}
		encoded, err := json.Marshal(envelope)
		if err != nil {
			t.Fatal(err)
		}
		v.JSONLen = len(encoded)
		v.JSONTail = string(encoded[max(0, len(encoded)-400):])
	}
	return cases
}

func marshalString(t *testing.T, v any) string {
	t.Helper()
	encoded, err := json.Marshal(v)
	if err != nil {
		t.Fatal(err)
	}
	return string(encoded)
}

func keyringParity(t *testing.T) keyringVector {
	t.Helper()
	const phrase = "mật khẩu <&>"
	keyring, dek, recovery, err := newKeyringWithDEKBytes(newStream(), []byte(phrase))
	if err != nil {
		t.Fatal(err)
	}
	created := marshalString(t, keyring)
	if err = keyring.changePassword(newStream(), phrase, replacementPhrase); err != nil {
		t.Fatal(err)
	}
	return keyringVector{
		Password: phrase, JSON: created, RecoveryKey: string(recovery), DataKey: hex.EncodeToString(dek),
		NewPassword: replacementPhrase, ChangedJSON: marshalString(t, keyring),
	}
}

// deriveVectors cover the memory sizes Argon2 rounds down, the lane counts and
// the ends of the key and salt lengths.
func deriveVectors(t *testing.T) []deriveVector {
	t.Helper()
	params := func(memory, iterations uint32, parallelism uint8, keyLength uint32, salt int) KDFParams {
		return KDFParams{
			Algorithm: AlgorithmArgon2id, Memory: memory, Iterations: iterations, Parallelism: parallelism,
			KeyLength: keyLength, Salt: bytes.Repeat([]byte{0x5a}, salt),
		}
	}
	vectors := []deriveVector{
		{Password: []byte{0}, Params: params(32768, 2, 1, 16, 8), Key: ""},
		{Password: []byte("\xff\xfe not UTF-8"), Params: params(32769, 2, 3, 64, 64), Key: ""},
		{Password: []byte("correct horse"), Params: params(32799, 2, 8, 32, 9), Key: ""},
		{Password: bytes.Repeat([]byte("long"), 100), Params: params(33000, 3, 5, 33, 16), Key: ""},
		{Password: []byte("correct horse"), Params: params(32768, 6, 2, 63, 16), Key: ""},
	}
	for i := range vectors {
		key, err := DeriveKeyBytes(vectors[i].Password, vectors[i].Params)
		if err != nil {
			t.Fatal(err)
		}
		vectors[i].Key = hex.EncodeToString(key)
	}
	return vectors
}

type edit struct{ name, old, new string }

// edited applies each edit alone to valid.
func edited(t *testing.T, valid string, edits []edit) []decodeVector {
	t.Helper()
	vectors := make([]decodeVector, 0, len(edits))
	for _, e := range edits {
		if !strings.Contains(valid, e.old) {
			t.Fatalf("edit %q does not apply", e.name)
		}
		vectors = append(vectors, decodeVector{Name: e.name, Input: []byte(strings.Replace(valid, e.old, e.new, 1)), KeyID: "", Result: ""})
	}
	return vectors
}

func whole(name, input string) decodeVector {
	return decodeVector{Name: name, Input: []byte(input), KeyID: "", Result: ""}
}

func envelopeEdits(t *testing.T) []decodeVector {
	t.Helper()
	envelope, err := sealV2(newStream(), testAssociatedData(), testKey(), []byte("top secret"))
	if err != nil {
		t.Fatal(err)
	}
	valid := marshalString(t, envelope)
	nonce := base64.StdEncoding.EncodeToString(envelope.Nonce)
	ciphertext := base64.StdEncoding.EncodeToString(envelope.Ciphertext)
	numbers := marshalString(t, []any{2, envelope.Algorithm, envelope.KeyID, nonce, ciphertext})
	vectors := edited(t, valid, []edit{
		{"unchanged", opening, opening},
		{"whitespace", opening, " \t\r\n{ "},
		{"trailing whitespace", closing, "} \n"},
		{"escaped field name", versionName, `"\u0076ersion"`},
		{"escaped value", `xchacha20-`, `xchacha20\u002d`},
		{"unknown field", opening, `{"extra":1,`},
		{"unknown nested field", opening, `{"extra":{"a":[null]},`},
		{"duplicate field", opening, `{"version":2,`},
		{"duplicate field, first wrong", opening, `{"version":1,`},
		{"duplicate field, last wrong", closing, `,"version":1}`},
		{"field name in another case", versionName, `"VERSION"`},
		{"field name with a long s", versionName, `"ver` + "\u017f" + `ion"`},
		{"field name with a Kelvin sign", `"key_id"`, `"` + "\u212a" + `ey_id"`},
		{"missing version", `"version":2,`, ``},
		{"missing key ID", `"key_id":"` + testKeyID + `",`, ``},
		{"null version", versionField, `"version":null`},
		{"null after version", closing, `,"version":null}`},
	})
	vectors = append(vectors, edited(t, valid, valueEdits(t, &envelope))...)
	return append(vectors,
		whole("empty input", ""),
		whole("null", "null"),
		whole("empty object", "{}"),
		whole("array of the values", numbers),
		whole("string", `"envelope"`),
		whole("number", "2"),
		whole("deep nesting", strings.Repeat("[", 20000)),
	)
}

// valueEdits change the values and the syntax around them.
func valueEdits(t *testing.T, envelope *Envelope) []edit {
	t.Helper()
	nonce := base64.StdEncoding.EncodeToString(envelope.Nonce)
	ciphertext := base64.StdEncoding.EncodeToString(envelope.Ciphertext)
	quoted := `"nonce":"` + nonce + `"`
	return []edit{
		{"null nonce", quoted, `"nonce":null`},
		{"string version", versionField, `"version":"2"`},
		{"fraction version", versionField, `"version":2.0`},
		{"exponent version", versionField, `"version":2e0`},
		{"negative version", versionField, `"version":-2`},
		{"negative zero version", versionField, `"version":-0`},
		{"leading zero version", versionField, `"version":02`},
		{"signed version", versionField, `"version":+2`},
		{"version above uint32", versionField, `"version":4294967298`},
		{"huge version", versionField, `"version":1e999`},
		{"version 1", versionField, `"version":1`},
		{"other algorithm", `xchacha20-poly1305`, `aes-gcm`},
		{"algorithm as a number", `"xchacha20-poly1305"`, `1`},
		{"empty key ID", testKeyID, ``},
		{"other key ID", testKeyID, `another`},
		{"invalid UTF-8 key ID", testKeyID, "note-\xff"},
		{"lone surrogate key ID", testKeyID, `\ud800`},
		{"raw control character", testKeyID, "note\x01body"},
		{"unknown escape", testKeyID, `note\'body`},
		{"truncated nonce", quoted, `"nonce":"AAAA"`},
		{"empty nonce", quoted, `"nonce":""`},
		{"nonce as numbers", quoted, `"nonce":` + byteArray(envelope.Nonce)},
		{"nonce with a newline", quoted, `"nonce":"` + nonce[:4] + `\n` + nonce[4:] + `"`},
		{"nonce with a space", quoted, `"nonce":"` + nonce[:4] + ` ` + nonce[4:] + `"`},
		{"unpadded ciphertext", ciphertext, strings.TrimRight(ciphertext, "=")},
		{"URL alphabet ciphertext", ciphertext, strings.NewReplacer("+", "-", "/", "_").Replace(ciphertext)},
		{"excess padding", ciphertext, ciphertext + "===="},
		{"set trailing bits", ciphertext, trailingBits(t, ciphertext)},
		{"tampered ciphertext", ciphertext, "A" + ciphertext[1:]},
		{"ciphertext below the tag", ciphertext, "AAAA"},
		{"trailing comma", closing, ",}"},
		{"trailing data", closing, "} x"},
		{"second value", closing, "}{}"},
		{"trailing NUL", closing, "}\x00"},
		{"byte order mark", opening, "\ufeff{"},
		{"comment", opening, "{/**/"},
		{"truncated", closing, ""},
	}
}

func byteArray(b []byte) string {
	numbers := make([]string, len(b))
	for i, v := range b {
		numbers[i] = strconv.Itoa(int(v))
	}
	return "[" + strings.Join(numbers, ",") + "]"
}

// trailingBits returns padded base64 with an unused bit of its last symbol set,
// which decodes to the same bytes where trailing bits are not checked.
func trailingBits(t *testing.T, encoded string) string {
	t.Helper()
	const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
	last := len(strings.TrimRight(encoded, "=")) - 1
	if last == len(encoded)-1 {
		t.Fatal("the value has no padding")
	}
	return encoded[:last] + string(alphabet[strings.IndexByte(alphabet, encoded[last])|1]) + encoded[last+1:]
}

// replacedKeyIDs are envelopes whose key ID is not valid Unicode. Go reads U+FFFD
// there, so they open for a caller that names the replaced string.
func replacedKeyIDs(t *testing.T) []decodeVector {
	t.Helper()
	const keyID = "note-\ufffd"
	ad := testAssociatedData()
	ad.KeyID = keyID
	envelope, err := sealV2(newStream(), ad, testKey(), []byte("top secret"))
	if err != nil {
		t.Fatal(err)
	}
	vectors := edited(t, marshalString(t, envelope), []edit{
		{"invalid UTF-8 read as the key ID", keyID, "note-\xff"},
		{"lone surrogate read as the key ID", keyID, `note-\ud800`},
	})
	for i := range vectors {
		vectors[i].KeyID = keyID
	}
	return vectors
}

func envelopeVectors(t *testing.T) []decodeVector {
	t.Helper()
	vectors := append(envelopeEdits(t), replacedKeyIDs(t)...)
	for i := range vectors {
		var envelope Envelope
		if err := json.Unmarshal(vectors[i].Input, &envelope); err != nil {
			vectors[i].Result = string(errcode.InvalidArgument)
			continue
		}
		ad := testAssociatedData()
		if vectors[i].KeyID != "" {
			ad.KeyID = vectors[i].KeyID
		}
		_, err := OpenWithAD(testKey(), &envelope, ad)
		vectors[i].Result = resultOf(err)
	}
	return vectors
}

func keyringVectors(t *testing.T) []decodeVector {
	t.Helper()
	valid := marshalString(t, cheapKeyring(t))
	vectors := edited(t, valid, []edit{
		{"unchanged", opening, opening},
		{"unknown field", opening, `{"extra":1,`},
		{"unknown kdf field", `"algorithm":"argon2id"`, `"extra":1,"algorithm":"argon2id"`},
		{"unknown wrapped field", versionField, `"extra":1,"version":2`},
		{"duplicate field", opening, `{"version":1,`},
		{"duplicate kdf", opening, `{"master_kdf":{},`},
		{"field name in another case", `"master_kdf"`, `"Master_KDF"`},
		{"version 2", `{"version":1`, `{"version":2`},
		{"version 0", `{"version":1`, `{"version":0`},
		{"no version", `"version":1,`, ``},
		{"other kdf algorithm", `"argon2id"`, `"argon2i"`},
		{"memory too low", memoryField, `"memory":32767`},
		{"memory too high", memoryField, `"memory":262145`},
		{"memory of 4 TiB", memoryField, `"memory":4294967295`},
		{"memory above uint32", memoryField, `"memory":4294967296`},
		{"too few iterations", `"iterations":2`, `"iterations":1`},
		{"too many iterations", `"iterations":2`, `"iterations":7`},
		{"no lanes", lanesField, `"parallelism":0`},
		{"too many lanes", lanesField, `"parallelism":9`},
		{"lanes above uint8", lanesField, `"parallelism":257`},
		{"key too short", keyLengthField, `"key_length":15`},
		{"key too long", keyLengthField, `"key_length":65`},
		{"key length the cipher refuses", keyLengthField, `"key_length":16`},
		{"short salt", `"salt":"`, `"salt":"AAAA","unused":"`},
		{"negative memory", memoryField, `"memory":-1`},
		{"version 1 envelope", versionField, `"version":1`},
		{"other wrapped key ID", `"key_id":"dek"`, `"key_id":"another"`},
	})
	beforeWrap, _, wrapFound := strings.Cut(valid, `"recovery_wrapped"`)
	beforeRecovery, _, recoveryFound := strings.Cut(valid, `,"recovery_kdf"`)
	if !wrapFound || !recoveryFound {
		t.Fatal("the keyring has no recovery half")
	}
	vectors = append(
		vectors,
		whole("null recovery wrap", beforeWrap+`"recovery_wrapped":null}`),
		whole("no recovery half", beforeRecovery+closing),
		whole("null", "null"),
		whole("empty object", "{}"),
		whole("array", "[1]"),
		whole("trailing data", valid+"x"),
	)
	for i := range vectors {
		var keyring Keyring
		if err := json.Unmarshal(vectors[i].Input, &keyring); err != nil {
			vectors[i].Result = string(errcode.InvalidArgument)
			continue
		}
		_, err := keyring.UnlockWithPassword(primaryPhrase)
		vectors[i].Result = resultOf(err)
	}
	return vectors
}

func generateParity(t *testing.T) []byte {
	t.Helper()
	stream := make([]byte, streamBytes)
	if _, err := io.ReadFull(newStream(), stream); err != nil {
		t.Fatal(err)
	}
	original, err := os.ReadFile("testdata/keyring.json")
	if err != nil {
		t.Fatal(err)
	}
	encoded, err := json.MarshalIndent(parity{
		OriginalKeyring: string(original),
		Stream:          hex.EncodeToString(stream), Seal: sealVectors(t), Keyring: keyringParity(t),
		Derive: deriveVectors(t), Envelope: envelopeVectors(t), Keyrings: keyringVectors(t),
	}, "", " ")
	if err != nil {
		t.Fatal(err)
	}
	return append(encoded, '\n')
}

// Regenerate with -update; the Go core is frozen, so a difference here means the
// vectors were edited.
func TestParityVectorsForTheRustPortAreCurrent(t *testing.T) {
	t.Parallel()
	got := generateParity(t)
	if f := flag.Lookup("update"); f != nil && f.Value.String() == "true" {
		if err := os.WriteFile(parityFile, got, 0o600); err != nil {
			t.Fatal(err)
		}
	}
	want, err := os.ReadFile(parityFile)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(got, want) {
		t.Fatal("stale vectors, run `go tool task test-pkg PKG='./internal/crypto/ -update' RUN=ParityVectors`")
	}
}
