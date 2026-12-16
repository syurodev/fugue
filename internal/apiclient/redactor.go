package apiclient

import (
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
	det   *secrets.Detector
	short []redact.Secret
}

// NewRedactor builds a Redactor initialized with the provided secret values.
func NewRedactor(usedSecrets []redact.Secret) *Redactor {
	known := make([]secrets.KnownValue, 0, len(usedSecrets))
	seenShort := make(map[string]bool)
	var short []redact.Secret
	for _, s := range usedSecrets {
		raw := s.Reveal()
		if raw == "" {
			continue
		}
		if utf8.RuneCountInString(raw) < minKnownValueRunes {
			if !seenShort[raw] {
				seenShort[raw] = true
				short = append(short, s)
			}
			continue
		}
		known = append(known, secrets.KnownValue{
			Value: s,
			Kind:  secrets.KindVault,
		})
	}
	slices.SortFunc(short, func(a, b redact.Secret) int {
		la, lb := len(a.Reveal()), len(b.Reveal())
		if la != lb {
			return lb - la
		}
		return strings.Compare(a.Reveal(), b.Reveal())
	})
	return &Redactor{det: secrets.New(known, secrets.Options{}), short: short}
}

// Redact replaces every known secret value (of any non-empty length) and
// recognized secret pattern in text with a fixed kind marker.
func (r *Redactor) Redact(text string) string {
	var findings []secrets.Finding
	if r == nil || r.det == nil {
		findings = secrets.Find(text)
	} else {
		findings = r.det.Find(text)
	}
	if r != nil && len(r.short) > 0 {
		findings = mergeShortFindings(text, findings, r.short)
	}
	return secrets.Mask(text, findings)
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
