package apiclient

import (
	"encoding/base64"
	"encoding/json"
	"regexp"
	"slices"
	"strconv"
	"strings"

	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/secrets"
)

var varRefSpanRe = regexp.MustCompile(`\{\{[^{}]*\}\}`)

type curlSecretExtractor struct {
	pending   []PendingSecret
	rawVals   []redact.Secret
	draftVals []redact.Secret
	urlVals   []redact.Secret
	used      map[string]int
}

func finalizeCurlSecrets(req *Request, dropped, warnings, extraSecrets []string) ParseCurlResult {
	ext := &curlSecretExtractor{used: make(map[string]int)}
	for _, s := range extraSecrets {
		if s != "" {
			ext.rawVals = append(ext.rawVals, redact.NewSecret(s))
		}
	}
	ext.extractAuth(req)
	if ht, ok := req.Target.(*HTTPTarget); ok && ht != nil {
		ext.extractURLSecrets(ht)
		ext.extractHeaders(req, ht)
		ext.extractQuery(ht)
		ext.extractBody(ht)
	}
	draftRed := NewRedactor(ext.draftVals)
	urlRed := NewRedactor(ext.urlVals)
	metaRed := NewRedactor(ext.rawVals)
	redactedReq := redactDraftRequest(draftRed, urlRed, req)
	return ParseCurlResult{
		Request:        redactedReq,
		PendingSecrets: ext.pending,
		DroppedFlags:   redactStrings(metaRed, dropped),
		Warnings:       redactStrings(metaRed, warnings),
	}
}

func (e *curlSecretExtractor) allocVar(base, rawVal, source string) string {
	norm := sanitizeCurlVarName(base)
	e.used[norm]++
	name := norm
	if e.used[norm] > 1 {
		name = norm + "_" + strconv.Itoa(e.used[norm])
	}
	if rawVal != "" {
		sec := redact.NewSecret(rawVal)
		e.rawVals = append(e.rawVals, sec)
		if len(rawVal) >= 4 {
			e.draftVals = append(e.draftVals, sec)
			if source == "url" {
				e.urlVals = append(e.urlVals, sec)
			}
		}
	}
	e.pending = append(e.pending, PendingSecret{VariableName: name, Source: source})
	return "{{" + name + "}}"
}

func sanitizeCurlVarName(raw string) string {
	var b strings.Builder
	for _, r := range strings.ToLower(raw) {
		switch {
		case (r >= 'a' && r <= 'z') || (r >= '0' && r <= '9') || r == '_':
			b.WriteRune(r)
		default:
			b.WriteByte('_')
		}
	}
	out := strings.Trim(b.String(), "_")
	if out == "" {
		return "secret"
	}
	if out[0] >= '0' && out[0] <= '9' {
		return "v_" + out
	}
	return out
}

func (e *curlSecretExtractor) extractAuth(req *Request) {
	if req.Auth == nil {
		return
	}
	if req.Auth.Password != "" && !varRefExact.MatchString(req.Auth.Password) {
		req.Auth.Password = e.allocVar("basic_password", req.Auth.Password, "auth.password")
	}
	if req.Auth.Token != "" && !varRefExact.MatchString(req.Auth.Token) {
		req.Auth.Token = e.allocVar("bearer_token", req.Auth.Token, "auth.token")
	}
	if req.Auth.APIKeyValue != "" && !varRefExact.MatchString(req.Auth.APIKeyValue) {
		req.Auth.APIKeyValue = e.allocVar("api_key", req.Auth.APIKeyValue, "auth.api_key")
	}
}

func (e *curlSecretExtractor) extractHeaders(req *Request, ht *HTTPTarget) {
	kept := make([]KeyValue, 0, len(ht.Headers))
	for _, h := range ht.Headers {
		if h.Value == "" || varRefExact.MatchString(strings.TrimSpace(h.Value)) {
			kept = append(kept, h)
			continue
		}
		if e.tryConsumeAuthHeader(req, h) {
			continue
		}
		if isSecretLookingKey(h.Key) || isSensitiveHeader(h.Key) || len(secrets.Find(h.Value)) > 0 {
			h.Value = e.allocVar(h.Key, h.Value, "header."+h.Key)
		}
		kept = append(kept, h)
	}
	ht.Headers = kept
}

func (e *curlSecretExtractor) tryConsumeAuthHeader(req *Request, h KeyValue) bool {
	if req.Auth != nil {
		return false
	}
	if strings.EqualFold(h.Key, "Authorization") {
		return e.tryConsumeAuthorizationValue(req, h.Value)
	}
	if strings.EqualFold(h.Key, "X-Api-Key") {
		req.Auth = &Auth{
			Type:        AuthAPIKey,
			APIKeyName:  h.Key,
			APIKeyValue: e.allocVar("api_key", h.Value, "header."+h.Key),
			APIKeyIn:    curlSpecHeader,
		}
		return true
	}
	return false
}

func (e *curlSecretExtractor) tryConsumeAuthorizationValue(req *Request, val string) bool {
	if tok, ok := cutScheme(val, "Bearer "); ok {
		req.Auth = &Auth{Type: AuthBearer, Token: e.allocVar("bearer_token", tok, "header.Authorization")}
		return true
	}
	if b64, ok := cutScheme(val, "Basic "); ok {
		if user, pass, ok := decodeBasicCreds(b64); ok {
			sec := redact.NewSecret(b64)
			e.rawVals = append(e.rawVals, sec)
			if len(b64) >= 4 {
				e.draftVals = append(e.draftVals, sec)
			}
			req.Auth = &Auth{Type: AuthBasic, Username: user, Password: e.allocVar("basic_password", pass, "header.Authorization")}
			return true
		}
	}
	return false
}

func cutScheme(val, prefix string) (string, bool) {
	if len(val) <= len(prefix) || !strings.EqualFold(val[:len(prefix)], prefix) {
		return "", false
	}
	return strings.TrimSpace(val[len(prefix):]), true
}

func decodeBasicCreds(b64 string) (user, pass string, ok bool) {
	raw, err := base64.StdEncoding.DecodeString(strings.TrimSpace(b64))
	if err != nil {
		return "", "", false
	}
	u, p, found := strings.Cut(string(raw), ":")
	if !found {
		return "", "", false
	}
	return u, p, true
}

func (e *curlSecretExtractor) extractURLSecrets(ht *HTTPTarget) {
	if ht.URL == "" || varRefExact.MatchString(ht.URL) {
		return
	}
	findings := secrets.Find(ht.URL)
	if len(findings) == 0 {
		ht.URL = e.extractEncodedURLSecrets(ht.URL)
		return
	}
	var b strings.Builder
	cursor := 0
	for _, f := range findings {
		if f.Start < cursor {
			continue
		}
		b.WriteString(ht.URL[cursor:f.Start])
		b.WriteString(e.allocVar("url_secret", ht.URL[f.Start:f.End], "url"))
		cursor = f.End
	}
	b.WriteString(ht.URL[cursor:])
	ht.URL = e.extractEncodedURLSecrets(b.String())
}

func (e *curlSecretExtractor) extractQuery(ht *HTTPTarget) {
	for i, q := range ht.Query {
		if q.Value == "" || varRefExact.MatchString(q.Value) {
			continue
		}
		if isSecretLookingKey(q.Key) || len(secrets.Find(q.Value)) > 0 || decodedSecretFound(q.Value) {
			ht.Query[i].Value = e.allocVar(q.Key, q.Value, "query."+q.Key)
		}
	}
}

func (e *curlSecretExtractor) extractBody(ht *HTTPTarget) {
	if ht.Body == nil {
		return
	}
	e.extractFormParts(ht.Body.Form)
	e.extractMultipartParts(ht.Body.Multipart)
	if ht.Body.Text != "" {
		if ht.Body.Kind == BodyJSON {
			ht.Body.Text = e.extractJSONSecrets(ht.Body.Text)
		}
		ht.Body.Text = e.extractBodyFindings(ht.Body.Text)
	}
}

func (e *curlSecretExtractor) extractJSONSecrets(raw string) string {
	var doc any
	if err := json.Unmarshal([]byte(raw), &doc); err != nil {
		return raw
	}
	changed := e.walkJSONSecrets(doc)
	if !changed {
		return raw
	}
	enc, err := json.Marshal(doc)
	if err != nil {
		return raw
	}
	return string(enc)
}

func (e *curlSecretExtractor) walkJSONSecrets(node any) bool {
	switch v := node.(type) {
	case map[string]any:
		return e.walkJSONObject(v)
	case []any:
		changed := false
		for _, elem := range v {
			if e.walkJSONSecrets(elem) {
				changed = true
			}
		}
		return changed
	default:
		return false
	}
}

func (e *curlSecretExtractor) walkJSONObject(obj map[string]any) bool {
	keys := make([]string, 0, len(obj))
	for k := range obj {
		keys = append(keys, k)
	}
	slices.Sort(keys)
	changed := false
	for _, k := range keys {
		val := obj[k]
		str, isStr := val.(string)
		if isStr && str != "" && !varRefExact.MatchString(str) && isSecretLookingKey(k) {
			obj[k] = e.allocVar(k, str, "body."+k)
			changed = true
			continue
		}
		if e.walkJSONSecrets(val) {
			changed = true
		}
	}
	return changed
}

func (e *curlSecretExtractor) extractFormParts(form []KeyValue) {
	for i, f := range form {
		if f.Value == "" || varRefExact.MatchString(f.Value) {
			continue
		}
		if isSecretLookingKey(f.Key) || len(secrets.Find(f.Value)) > 0 || decodedSecretFound(f.Value) {
			form[i].Value = e.allocVar(f.Key, f.Value, "form."+f.Key)
		}
	}
}

func (e *curlSecretExtractor) extractMultipartParts(parts []MultipartPart) {
	for i, p := range parts {
		if p.Value == "" || varRefExact.MatchString(p.Value) {
			continue
		}
		if isSecretLookingKey(p.Name) || len(secrets.Find(p.Value)) > 0 {
			parts[i].Value = e.allocVar(p.Name, p.Value, "multipart."+p.Name)
		}
	}
}

func (e *curlSecretExtractor) extractBodyFindings(text string) string {
	findings := secrets.Find(text)
	if len(findings) == 0 {
		return text
	}
	var b strings.Builder
	cursor := 0
	for _, f := range findings {
		if f.Start < cursor {
			continue
		}
		b.WriteString(text[cursor:f.Start])
		placeholder := e.allocVar("body_secret", text[f.Start:f.End], "body")
		b.WriteString(placeholder)
		cursor = f.End
	}
	b.WriteString(text[cursor:])
	return b.String()
}

func isSecretLookingKey(key string) bool {
	lower := strings.ToLower(strings.TrimSpace(key))
	for _, kw := range []string{"token", "secret", "password", "passwd", "api_key", "apikey", "auth", "credential", "key"} {
		if strings.Contains(lower, kw) {
			return true
		}
	}
	return false
}

func redactOutsideTemplates(r *Redactor, s string) string {
	if r == nil || s == "" {
		return s
	}
	matches := varRefSpanRe.FindAllStringIndex(s, -1)
	if len(matches) == 0 {
		return r.Redact(s)
	}
	var b strings.Builder
	cursor := 0
	for _, m := range matches {
		if m[0] > cursor {
			b.WriteString(r.Redact(s[cursor:m[0]]))
		}
		b.WriteString(s[m[0]:m[1]])
		cursor = m[1]
	}
	if cursor < len(s) {
		b.WriteString(r.Redact(s[cursor:]))
	}
	return b.String()
}

func redactDraftRequest(r, urlRed *Redactor, req *Request) Request {
	out := *req
	// out.Name is rebuilt from the final URL below for HTTP targets.
	out.Name = redactOutsideTemplates(urlRed, out.Name)
	out.Description = redactOutsideTemplates(r, out.Description)
	out.Auth = redactAuthOutsideTemplates(r, out.Auth)
	out.Variables = redactVariables(r, out.Variables)
	if ht, ok := out.Target.(*HTTPTarget); ok && ht != nil {
		cp := *ht
		cp.URL = redactOutsideTemplates(urlRed, cp.URL)
		// The Name comes from the final URL only. A URL secret cut out of the
		// URL must not survive as a fragment of the Name (FUG-399).
		out.Name = deriveRequestName(cp.Method, cp.URL)
		cp.Query = redactKVsOutsideTemplates(r, cp.Query)
		cp.Headers = redactKVsOutsideTemplates(r, cp.Headers)
		if cp.Body != nil {
			b := *cp.Body
			b.Text = redactOutsideTemplates(r, b.Text)
			b.Form = redactKVsOutsideTemplates(r, b.Form)
			b.Multipart = redactMultipartOutsideTemplates(r, b.Multipart)
			cp.Body = &b
		}
		out.Target = &cp
	}
	return out
}

func redactAuthOutsideTemplates(r *Redactor, a *Auth) *Auth {
	if a == nil {
		return nil
	}
	cp := *a
	cp.Password = redactOutsideTemplates(r, cp.Password)
	cp.Token = redactOutsideTemplates(r, cp.Token)
	cp.APIKeyName = redactOutsideTemplates(r, cp.APIKeyName)
	cp.APIKeyValue = redactOutsideTemplates(r, cp.APIKeyValue)
	return &cp
}

func redactKVsOutsideTemplates(r *Redactor, in []KeyValue) []KeyValue {
	if len(in) == 0 {
		return nil
	}
	out := make([]KeyValue, len(in))
	for i, kv := range in {
		out[i] = KeyValue{Key: redactOutsideTemplates(r, kv.Key), Value: redactOutsideTemplates(r, kv.Value)}
	}
	return out
}

func redactMultipartOutsideTemplates(r *Redactor, in []MultipartPart) []MultipartPart {
	if len(in) == 0 {
		return nil
	}
	out := make([]MultipartPart, len(in))
	for i, p := range in {
		out[i] = MultipartPart{
			Name:     redactOutsideTemplates(r, p.Name),
			Value:    redactOutsideTemplates(r, p.Value),
			FilePath: redactOutsideTemplates(r, p.FilePath),
		}
	}
	return out
}

func redactStrings(r *Redactor, in []string) []string {
	if len(in) == 0 {
		return nil
	}
	out := make([]string, len(in))
	for i, s := range in {
		out[i] = r.Redact(s)
	}
	return out
}
