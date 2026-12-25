package secrets

import (
	"encoding/base64"
	"encoding/json"
	"flag"
	"maps"
	"os"
	"slices"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/redact"
)

var _ = flag.Bool("update", false, "rewrite the vectors the Rust port reads")

// parityFile is read by the Rust port (core/crates/secrets). It lives there so a regenerated file
// runs the Rust gates in CI. Texts are base64, so no scanner takes a fixture for a secret.
const parityFile = "../../core/crates/secrets/testdata/vectors.json"

type paritySpan struct {
	Start int    `json:"start"`
	End   int    `json:"end"`
	Kind  string `json:"kind"`
}

type parityCase struct {
	Text  string       `json:"text"`
	Spans []paritySpan `json:"spans"`
}

type parityKnown struct {
	Value string `json:"value"`
	Kind  string `json:"kind"`
	Key   string `json:"key"`
}

type parityVectors struct {
	Known []parityKnown `json:"known"`
	Plain []parityCase  `json:"plain"`
	With  []parityCase  `json:"with_known"`
}

func parityKnownValues() []KnownValue {
	return []KnownValue{
		{Value: redact.NewSecret("abcdefgh"), Kind: KindVault},
		{Value: redact.NewSecret("bcdefghi"), Kind: KindCredential},
		{Value: redact.NewSecret("cdefghij"), Kind: KindEnv, Key: "apiToken"},
		{Value: redact.NewSecret("defghijk"), Kind: KindEnv, Key: "PATH"},
		{Value: redact.NewSecret("shorter"), Kind: KindVault},
		{Value: redact.NewSecret("ééééééé"), Kind: KindVault},
		{Value: redact.NewSecret("éééééééé"), Kind: KindVault},
		{Value: redact.NewSecret("duplicate-value"), Kind: KindVault},
		{Value: redact.NewSecret("duplicate-value"), Kind: KindCredential},
		{Value: redact.NewSecret("xxabcdefghxx"), Kind: KindCredential},
		{Value: redact.NewSecret("\x80\x80\x80\x80\x80\x80\x80\x80"), Kind: KindVault},
		{Value: redact.NewSecret("abcd1234"), Kind: "other"},
	}
}

// parityFragments are the pieces the generated texts are made of.
func parityFragments() []string {
	a := strings.Repeat("a1", 24)
	out := []string{
		"\n", "\r\n", " ", "\t", "\u00a0", "\u2003", "=", ":", "\"", "'", "\\", ",", "{", "}", "(", ")", "$", "<", ">", "-", "_", ".", "é", "ß", "ǅ", "Σ", "٣", "Ⅻ",
		"export ", "apiToken", "API_KEY", "apiKey", "PASSWORD", "dbPasswd", "myPrivate", "AWS_REGION", "awsRegion", "APIKey", "normal", "1TOKEN", "tokenÉcole", "écoleToken", "aB_key", "xKEY", "HTTPSecretURL", "paſſword", "ToKen9",
		"abcd1234", "abc", "true", "NULL", "example", "placeholder", "changeme", "1234567", "12345678", "xxxx", "éabc", "value with space",
		"abcdefgh", "ij", "xx", "duplicate-value", "defghijk", "ééééééé", "é",
		"-----BEGIN ", "-----END ", "RSA ", "EC ", "PRIVATE KEY-----", "QUJD", "Proc-Type: 4,ENCRYPTED", "DEK-Info: x",
		"AKIA", "ASIA", strings.Repeat("A1", 8), "ghp_", "github_pat_", "xoxb-", "xoxz-", "sk-", "sk-ant-", "AIza", "sk_live_", "rk_live_", "eyJ", a, a[:19], a[:20], a[:35], a[:36], "0123456789",
	}
	return out
}

func parityTexts() []string {
	texts := []string{""}
	fixtures := patternFixtures()
	for _, kind := range slices.Sorted(maps.Keys(fixtures)) {
		for _, v := range fixtures[kind] {
			texts = append(texts, v, "x "+v+" y", "é"+v+"é", "a"+v, v+"-", v+"a", "API_TOKEN="+v, `{"k": "`+v+`"}`)
		}
	}
	begin, end := "-----BEGIN "+"RSA PRIVATE KEY-----\n", "\n-----END "+"RSA PRIVATE KEY-----"
	body := strings.Repeat("QUJD", 10)
	texts = append(texts, begin+body+end, begin+body+end+"\r\nmore", "x"+begin+body+end, begin+body+end+"x",
		begin+"Proc-Type: 4,ENCRYPTED\nDEK-Info: AES\n\n"+body+end, begin+"abcdefgh\nQUJD"+end,
		"PASSWORD = 'abcd1234'", `PASSWORD="ab\"cd1234", next`, `PASSWORD="abcd1234" }`, `PASSWORD="abcd1234" + x`, "PASSWORD='abcd1234", "PASSWORD:", "=abcd1234",
		"  { \t\"apiKey\" : \"abcd1234\",", "export  apiToken=\u00a0abcd1234\u00a0", "a\nPASSWORD=abcd1234\nb\ntoken: efgh5678",
		"abcdefghij", "zzdefghijkzz", "xxabcdefghxx", "duplicate-value", "éééééééééé", "\U00010000\U00010000\U00010000\U00010000\U00010000\U00010000\U00010000\U00010000")
	// A fixed stream: the file must not change from run to run.
	state := uint32(626)
	next := func(n int) int {
		state = state*1664525 + 1013904223
		return int(state>>8) % n
	}
	fragments := parityFragments()
	for range 1500 {
		var b strings.Builder
		for range 1 + next(12) {
			b.WriteString(fragments[next(len(fragments))])
		}
		texts = append(texts, b.String())
	}
	return texts
}

func parityCases(d *Detector, texts []string) []parityCase {
	out := make([]parityCase, 0, len(texts))
	for _, text := range texts {
		found := d.Find(text)
		spans := make([]paritySpan, 0, len(found))
		for _, f := range found {
			spans = append(spans, paritySpan{f.Start, f.End, f.Kind})
		}
		out = append(out, parityCase{base64.StdEncoding.EncodeToString([]byte(text)), spans})
	}
	return out
}

// Regenerate with -update after a change of the detector.
func TestSecretVectorsForTheRustPortAreCurrent(t *testing.T) {
	t.Parallel()
	texts := parityTexts()
	v := parityVectors{Plain: parityCases(&Detector{}, texts), With: parityCases(New(parityKnownValues(), Options{}), texts)}
	for _, k := range parityKnownValues() {
		v.Known = append(v.Known, parityKnown{base64.StdEncoding.EncodeToString([]byte(k.Value.Reveal())), k.Kind, k.Key})
	}
	got, err := json.Marshal(v)
	if err != nil {
		t.Fatal(err)
	}
	got = append(got, '\n')
	if f, ok := flag.Lookup("update").Value.(flag.Getter); ok && f.Get() == true {
		if err = os.WriteFile(parityFile, got, 0o600); err != nil {
			t.Fatal(err)
		}
		return
	}
	want, err := os.ReadFile(parityFile)
	if err != nil {
		t.Fatal(err)
	}
	if diff := cmp.Diff(string(want), string(got)); diff != "" {
		t.Fatal("stale vectors, run `go tool task test-pkg PKG='./internal/secrets/ -update' RUN=TestSecretVectorsForTheRustPortAreCurrent`")
	}
}
