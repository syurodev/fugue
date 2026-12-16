package apiclient

import (
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/secrets"
)

// Redactor masks known secret values used by a request in outgoing text,
// headers, URLs and error messages by reusing internal/secrets' known-values
// automaton (API-E05).
type Redactor struct {
	det *secrets.Detector
}

// NewRedactor builds a Redactor initialized with the provided secret values.
func NewRedactor(usedSecrets []redact.Secret) *Redactor {
	known := make([]secrets.KnownValue, 0, len(usedSecrets))
	for _, s := range usedSecrets {
		if s.Reveal() == "" {
			continue
		}
		known = append(known, secrets.KnownValue{
			Value: s,
			Kind:  secrets.KindVault,
		})
	}
	return &Redactor{det: secrets.New(known, secrets.Options{})}
}

// Redact replaces every known secret value and recognized secret pattern in
// text with a fixed kind marker.
func (r *Redactor) Redact(text string) string {
	if r == nil || r.det == nil {
		return secrets.Mask(text, secrets.Find(text))
	}
	return secrets.Mask(text, r.det.Find(text))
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
