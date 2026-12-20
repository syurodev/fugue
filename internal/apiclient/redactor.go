package apiclient

import (
	"encoding/base64"
	"encoding/json"
	"net/url"
	"slices"
	"strings"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/secrets"
)

const minKnownValueRunes = 8

// Redactor masks known secret values used by a request in outgoing text,
// headers, URLs and error messages by reusing internal/secrets' known-values
// automaton (API-E05). Values shorter than internal/secrets' 8-rune floor are
// matched by exact substring inside Redact, longest first, so no non-empty
// secret value is left unmasked.
type Redactor struct {
	det    *secrets.Detector
	short  []redact.Secret
	maxLen int
}

// NewRedactor builds a Redactor initialized with the provided secret values,
// their URL-encoded variants (query and path escaped), and JSON-escaped variants.
func NewRedactor(usedSecrets []redact.Secret) *Redactor {
	b := newRedactorBuilder(len(usedSecrets) * 5)
	for _, s := range usedSecrets {
		raw := s.Reveal()
		if raw == "" {
			continue
		}
		b.addVariant(raw)
		b.addVariant(url.QueryEscape(raw))
		b.addVariant(url.PathEscape(raw))
		// A secret registered in its encoded form can be echoed decoded.
		if dec, err := url.PathUnescape(raw); err == nil && dec != raw {
			b.addVariant(dec)
		}
		if dec, err := url.QueryUnescape(raw); err == nil && dec != raw {
			b.addVariant(dec)
		}
		b.addJSONVariants(raw)
		if len(raw) >= 4 {
			b.addVariant(base64.StdEncoding.EncodeToString([]byte(raw)))
			b.addVariant(base64.RawStdEncoding.EncodeToString([]byte(raw)))
		}
	}
	slices.SortFunc(b.short, func(a, b redact.Secret) int {
		la, lb := len(a.Reveal()), len(b.Reveal())
		if la != lb {
			return lb - la
		}
		return strings.Compare(a.Reveal(), b.Reveal())
	})
	return &Redactor{det: secrets.New(b.known, secrets.Options{}), short: b.short, maxLen: b.maxLen}
}

func (b *redactorBuilder) addJSONVariants(raw string) {
	enc, err := json.Marshal(raw)
	if err != nil || len(enc) < 2 {
		return
	}
	inner := string(enc[1 : len(enc)-1])
	b.addVariant(inner)
	b.addVariant(strings.ReplaceAll(inner, "/", `\/`))
}

type redactorBuilder struct {
	known     []secrets.KnownValue
	short     []redact.Secret
	seenShort map[string]bool
	seenKnown map[string]bool
	maxLen    int
}

func newRedactorBuilder(capHint int) *redactorBuilder {
	return &redactorBuilder{
		known:     make([]secrets.KnownValue, 0, capHint),
		seenShort: make(map[string]bool),
		seenKnown: make(map[string]bool),
	}
}

func (b *redactorBuilder) addVariant(raw string) {
	if raw == "" {
		return
	}
	if len(raw) > b.maxLen {
		b.maxLen = len(raw)
	}
	sec := redact.NewSecret(raw)
	if utf8.RuneCountInString(raw) < minKnownValueRunes {
		if !b.seenShort[raw] {
			b.seenShort[raw] = true
			b.short = append(b.short, sec)
		}
		return
	}
	if !b.seenKnown[raw] {
		b.seenKnown[raw] = true
		b.known = append(b.known, secrets.KnownValue{Value: sec, Kind: secrets.KindVault})
	}
}

// MaxSecretLen returns the maximum byte length among registered secret variants.
func (r *Redactor) MaxSecretLen() int {
	if r == nil {
		return 0
	}
	return r.maxLen
}

// ContainsSecret reports whether text contains any known secret value or pattern.
func (r *Redactor) ContainsSecret(text string) bool {
	if text == "" {
		return false
	}
	return r.Redact(text) != text
}

// Redact replaces every known secret value (of any non-empty length) and
// recognized secret pattern in text with a fixed kind marker.
func (r *Redactor) Redact(text string) string {
	findings := r.findAll(text)
	return secrets.Mask(text, findings)
}

func (r *Redactor) findAll(text string) []secrets.Finding {
	var findings []secrets.Finding
	if r == nil || r.det == nil {
		findings = secrets.Find(text)
	} else {
		findings = r.det.Find(text)
	}
	if r != nil && len(r.short) > 0 {
		findings = mergeShortFindings(text, findings, r.short)
	}
	return findings
}

// RedactPrefix redacts text while keeping up to overlap trailing bytes in carry
// so a secret split across chunk boundaries is never emitted partially. Any
// finding that crosses the cut point is masked in emitted and excluded from carry.
func (r *Redactor) RedactPrefix(text string, overlap int) (emitted, carry string) {
	if overlap <= 0 || len(text) <= overlap {
		if overlap <= 0 {
			return r.Redact(text), ""
		}
		return "", text
	}
	cut := len(text) - overlap
	findings := r.findAll(text)
	var emitFindings []secrets.Finding
	emitEnd := cut
	for _, f := range findings {
		if f.Start >= cut {
			break
		}
		if f.End > emitEnd {
			emitEnd = f.End
		}
		emitFindings = append(emitFindings, f)
	}
	return secrets.Mask(text[:emitEnd], emitFindings), text[emitEnd:]
}

func mergeShortFindings(text string, findings []secrets.Finding, short []redact.Secret) []secrets.Finding {
	findings = appendShortFindings(text, findings, short)
	if len(findings) <= 1 {
		return findings
	}
	return coalesceFindings(findings)
}

func appendShortFindings(text string, findings []secrets.Finding, short []redact.Secret) []secrets.Finding {
	for _, s := range short {
		needle := s.Reveal()
		if needle == "" {
			continue
		}
		offset := 0
		for offset <= len(text)-len(needle) {
			idx := strings.Index(text[offset:], needle)
			if idx < 0 {
				break
			}
			start := offset + idx
			findings = append(findings, secrets.Finding{Start: start, End: start + len(needle), Kind: secrets.KindVault})
			offset = start + 1
		}
	}
	return findings
}

func coalesceFindings(findings []secrets.Finding) []secrets.Finding {
	slices.SortFunc(findings, func(a, b secrets.Finding) int {
		if a.Start != b.Start {
			return a.Start - b.Start
		}
		return b.End - a.End
	})
	merged := findings[:0]
	for _, f := range findings {
		if len(merged) == 0 || f.Start > merged[len(merged)-1].End {
			merged = append(merged, f)
			continue
		}
		prev := &merged[len(merged)-1]
		if f.End > prev.End {
			prev.End = f.End
		}
		if f.Kind == secrets.KindVault {
			prev.Kind = secrets.KindVault
		}
	}
	return merged
}

// RedactHeaders returns a copy of headers with sensitive header values masked
// and all other header values passed through Redact.
func (r *Redactor) RedactHeaders(headers []KeyValue) []KeyValue {
	if len(headers) == 0 {
		return nil
	}
	out := make([]KeyValue, len(headers))
	for i, h := range headers {
		val := h.Value
		if isSensitiveHeader(h.Key) && val != "" {
			val = "[secret:vault]"
		} else {
			val = r.Redact(val)
		}
		out[i] = KeyValue{
			Key:     h.Key,
			Value:   val,
			Enabled: h.Enabled,
		}
	}
	return out
}

// RedactError returns a redacted string representation of err.
func (r *Redactor) RedactError(err error) string {
	if err == nil {
		return ""
	}
	return r.Redact(err.Error())
}
