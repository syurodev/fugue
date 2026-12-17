package apiclient

import (
	"encoding/base64"
	"net/url"
	"strings"
	"unicode"
	"unicode/utf8"
)

func trimIncompleteTrailingUTF8(b []byte) []byte {
	for trim := 1; trim <= 3 && trim <= len(b); trim++ {
		if utf8.Valid(b[:len(b)-trim]) {
			return b[:len(b)-trim]
		}
	}
	return b
}

func (c *historyCollector) redactResponseBody() (redactedText, redactedB64 string) {
	if len(c.respBody) == 0 {
		return "", ""
	}
	bodyBytes := c.respBody
	if c.bodyTruncated && !utf8.Valid(bodyBytes) {
		bodyBytes = trimIncompleteTrailingUTF8(bodyBytes)
	}
	if utf8.Valid(bodyBytes) {
		redactedText = c.redactor.Redact(string(bodyBytes))
		if len(redactedText) > MaxHistoryBodyBytes {
			redactedText = trimUTF8(redactedText, MaxHistoryBodyBytes)
			c.bodyTruncated = true
		}
		return redactedText, ""
	}
	// Non-UTF-8 binary responses are stored losslessly as base64 after
	// redaction so invalid UTF-8 bytes are preserved without corruption.
	raw := []byte(c.redactor.Redact(string(bodyBytes)))
	if len(raw) > MaxHistoryBodyBytes {
		raw = raw[:MaxHistoryBodyBytes]
		c.bodyTruncated = true
	}
	return "", base64.StdEncoding.EncodeToString(raw)
}

// trimUTF8 cuts s to at most maxBytes without splitting a trailing multi-byte
// UTF-8 rune, avoiding replacing valid interior bytes.
func trimUTF8(s string, maxBytes int) string {
	if maxBytes <= 0 {
		return ""
	}
	if len(s) <= maxBytes {
		return s
	}
	cut := maxBytes
	for cut > 0 && !utf8.RuneStart(s[cut]) {
		cut--
	}
	if r, size := utf8.DecodeRuneInString(s[cut:]); r == utf8.RuneError && size == 1 {
		return s[:cut]
	}
	// If the rune starting at cut extends past maxBytes, drop it.
	_, size := utf8.DecodeRuneInString(s[cut:])
	if cut+size > maxBytes {
		return s[:cut]
	}
	return s[:cut+size]
}

func capSummaryString(s string, maxBytes int) string {
	if len(s) <= maxBytes {
		return s
	}
	if maxBytes <= 3 {
		return trimUTF8(s, maxBytes)
	}
	return trimUTF8(s, maxBytes-3) + "..."
}

func redactHistoryRequest(r *Redactor, req *Request) (historyRequest, bool) {
	out := historyRequest{
		Schema:      req.Schema,
		ID:          req.ID,
		Name:        r.Redact(req.Name),
		Description: r.Redact(req.Description),
		Protocol:    req.Protocol,
		Auth:        redactAuth(r, req.Auth),
		Extract:     append([]ExtractRule(nil), req.Extract...),
		Assert:      append([]AssertRule(nil), req.Assert...),
		Variables:   redactVariables(r, req.Variables),
	}
	var reqTruncated bool
	if ht, ok := httpTargetOf(req); ok {
		out.HTTP, reqTruncated = redactHTTPTarget(r, &ht)
	}
	return out, reqTruncated
}

func redactAuth(r *Redactor, a *Auth) *Auth {
	if a == nil {
		return nil
	}
	cp := *a
	cp.Username = r.Redact(cp.Username)
	cp.Password = r.Redact(cp.Password)
	cp.Token = r.Redact(cp.Token)
	cp.APIKeyName = r.Redact(cp.APIKeyName)
	cp.APIKeyValue = r.Redact(cp.APIKeyValue)
	return &cp
}

func redactVariables(r *Redactor, vars []Variable) []Variable {
	if len(vars) == 0 {
		return nil
	}
	out := make([]Variable, len(vars))
	for i, v := range vars {
		out[i] = Variable{Name: v.Name, Value: r.Redact(v.Value)}
	}
	return out
}

func sanitizeHistoryURL(r *Redactor, raw string) string {
	if raw == "" {
		return ""
	}
	stripped, _, _, hasUser := extractURLUserinfo(raw)
	target := raw
	if hasUser {
		target = stripped
	}
	if !isValidHistoryURL(target) {
		return "[invalid URL]"
	}
	return r.Redact(target)
}

func isValidHistoryURL(raw string) bool {
	for _, ch := range raw {
		if unicode.IsControl(ch) || unicode.Is(unicode.Cf, ch) {
			return false
		}
	}
	trimmed := strings.TrimSpace(raw)
	if hasLeadingValidTemplate(trimmed) && !hasMalformedScheme(trimmed) {
		return true
	}
	norm, _ := neutralizeValidTemplates(trimmed, "a")
	u, err := url.Parse(norm)
	if err != nil {
		return false
	}
	return (strings.EqualFold(u.Scheme, "http") || strings.EqualFold(u.Scheme, "https")) && u.Hostname() != ""
}

func redactHTTPTarget(r *Redactor, ht *HTTPTarget) (*HTTPTarget, bool) {
	cp := *ht
	cp.URL = sanitizeHistoryURL(r, cp.URL)
	cp.Query = redactKVs(r, cp.Query)
	cp.Headers = redactHistoryHeaders(r, cp.Headers)
	var reqTruncated bool
	if cp.Body != nil {
		b := *cp.Body
		b.Text = r.Redact(b.Text)
		if len(b.Text) > MaxHistoryRequestBodyBytes {
			b.Text = trimUTF8(b.Text, MaxHistoryRequestBodyBytes)
			reqTruncated = true
		}
		b.Form = redactKVs(r, b.Form)
		b.Multipart = redactMultipart(r, b.Multipart)
		cp.Body = &b
	}
	return &cp, reqTruncated
}

// redactHistoryHeaders keeps only cookie names (never values) for Set-Cookie and
// Cookie headers stored in history, and delegates all other headers to Redactor.
func redactHistoryHeaders(r *Redactor, headers []KeyValue) []KeyValue {
	if len(headers) == 0 {
		return nil
	}
	base := r.RedactHeaders(headers)
	for i, h := range headers {
		switch strings.ToLower(strings.TrimSpace(h.Key)) {
		case "set-cookie":
			base[i].Value = maskSetCookieNameOnly(h.Value)
		case "cookie":
			base[i].Value = maskCookieNamesOnly(h.Value)
		}
	}
	return base
}

func maskSetCookieNameOnly(raw string) string {
	pair, _, _ := strings.Cut(raw, ";")
	name, _, hasEq := strings.Cut(strings.TrimSpace(pair), "=")
	if !hasEq || name == "" {
		return "[redacted]"
	}
	return name + "=[redacted]"
}

func maskCookieNamesOnly(raw string) string {
	if strings.TrimSpace(raw) == "" {
		return ""
	}
	parts := strings.Split(raw, ";")
	out := make([]string, 0, len(parts))
	for _, p := range parts {
		name, _, hasEq := strings.Cut(strings.TrimSpace(p), "=")
		if !hasEq || name == "" {
			out = append(out, "[redacted]")
			continue
		}
		out = append(out, name+"=[redacted]")
	}
	return strings.Join(out, "; ")
}

func redactKVs(r *Redactor, kvs []KeyValue) []KeyValue {
	if len(kvs) == 0 {
		return nil
	}
	out := make([]KeyValue, len(kvs))
	for i, kv := range kvs {
		out[i] = KeyValue{Key: kv.Key, Value: r.Redact(kv.Value), Enabled: kv.Enabled}
	}
	return out
}

func redactMultipart(r *Redactor, parts []MultipartPart) []MultipartPart {
	if len(parts) == 0 {
		return nil
	}
	out := make([]MultipartPart, len(parts))
	for i, p := range parts {
		out[i] = MultipartPart{
			Name: p.Name, Value: r.Redact(p.Value), FilePath: p.FilePath,
			ContentType: p.ContentType, Enabled: p.Enabled,
		}
	}
	return out
}
