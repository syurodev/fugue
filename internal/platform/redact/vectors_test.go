package redact_test

import (
	"encoding/json"
	"flag"
	"os"
	"regexp"
	"testing"
	"unicode"
	"unicode/utf8"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/redact"
)

// vectorFile is read by the Rust port (core/crates/platform). It lives there so a regenerated
// file runs the Rust gates in CI.
const vectorFile = "../../../core/crates/platform/testdata/redact.json"

// foldedLetters lists every non-ASCII character that (?i) treats as an ASCII letter. It is
// where two regex engines could differ on the secret key pattern.
func foldedLetters() map[string]string {
	anyLetter := regexp.MustCompile(`(?i)^[a-z]$`)
	out := map[string]string{}
	for r := rune(utf8.RuneSelf); r <= unicode.MaxRune; r++ {
		if !utf8.ValidRune(r) || !anyLetter.MatchString(string(r)) {
			continue
		}
		for letter := 'a'; letter <= 'z'; letter++ {
			if regexp.MustCompile(`(?i)^` + string(letter) + `$`).MatchString(string(r)) {
				out[string(r)] = string(letter)
			}
		}
	}
	return out
}

func generateVectors(t *testing.T) []byte {
	t.Helper()
	keys := map[string]bool{}
	for _, key := range []string{
		"token", "TOKEN", "Authorization_Token", "access_tokens", "tok-en", "toke",
		"secret", "client_secret", "SecretAccessKey", "secre",
		"PassWord", "db.password", "passwd", "pass_word",
		"passphrase", "key_passphrase", "pass phrase",
		"recovery_key", "recoverykey", "RecoveryKey", "recovery__key", "recovery-key",
		"apikey", "ApiKeyValue", "api_key", "api-key",
		"credential", "credentials", "Credential", "creds",
		"privatekey", "privateKey", "private_key",
		"authorization", "cookie", "Set-Cookie", "Bearer", "Pwd", "pwd", "passing", "api key", "api.key", "api__key",
		"private.key", "private-key", "recovery.key", "recovery key", "user", "session_id", "", "tok\nen", "a\ntoken",
		"paſſword", "toKen", "ſecret", "apiKey", "ｔｏｋｅｎ", "tökén", "sécret",
	} {
		keys[key] = redact.SecretKey(key)
	}
	data, err := json.MarshalIndent(map[string]any{
		"mask": redact.Mask, "pattern": redact.SecretKeyPattern(), "secret_key": keys, "folded_letters": foldedLetters(),
	}, "", " ")
	if err != nil {
		t.Fatal(err)
	}
	return append(data, '\n')
}

// Regenerate with -update after a change of the pattern.
func TestVectorsForTheRustPortAreCurrent(t *testing.T) {
	t.Parallel()
	got := generateVectors(t)
	if f := flag.Lookup("update"); f != nil && f.Value.String() == "true" {
		if err := os.WriteFile(vectorFile, got, 0o600); err != nil {
			t.Fatal(err)
		}
		return
	}
	want, err := os.ReadFile(vectorFile)
	if err != nil {
		t.Fatal(err)
	}
	if diff := cmp.Diff(string(want), string(got)); diff != "" {
		t.Fatalf("stale vectors, run `go tool task test-pkg PKG='./internal/platform/redact/ -update' "+
			"RUN=TestVectorsForTheRustPortAreCurrent` (-file +code):\n%s", diff)
	}
}
