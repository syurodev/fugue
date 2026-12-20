package apiclient

import (
	"encoding/json"
	"net/http"
	"net/url"
	"strings"
	"unicode"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

func buildDraftRequest(st *curlState) (Request, error) {
	cleanURL, queryParams, userinfoUser, userinfoPass, hasUserinfo, err := resolveAndSplitCurlURL(st)
	if err != nil {
		return Request{}, err
	}
	headers := assembleCurlHeaders(st)
	if err := validateCurlHeaderChars(headers); err != nil {
		return Request{}, err
	}
	method := inferCurlMethod(st)
	if !isHTTPToken(method) {
		return Request{}, errcode.New(errcode.APIClientInvalid, "HTTP method must be a valid token")
	}
	body, queryExtra := assembleCurlBody(st, &headers)
	queryParams = append(queryParams, queryExtra...)
	queryParams = append(queryParams, parseURLEncodeItems(st.urlQueryItems, &st.warnings)...)

	var settings *HTTPSettings
	if st.followRedir != nil || st.verifyTLS != nil || st.timeoutSecs > 0 {
		settings = &HTTPSettings{
			TimeoutSeconds:  st.timeoutSecs,
			FollowRedirects: st.followRedir,
			VerifyTLS:       st.verifyTLS,
		}
	}
	auth := buildCurlAuth(st, userinfoUser, userinfoPass, hasUserinfo)
	if auth != nil {
		if err := validateAuthUsername(auth.Username); err != nil {
			return Request{}, err
		}
	}
	return Request{
		Schema:   CurrentSchemaVersion,
		Name:     deriveRequestName(method, cleanURL),
		Protocol: ProtocolHTTP,
		Target: &HTTPTarget{
			Method:   method,
			URL:      cleanURL,
			Query:    queryParams,
			Headers:  headers,
			Body:     body,
			Settings: settings,
		},
		Auth: auth,
	}, nil
}

func resolveAndSplitCurlURL(st *curlState) (cleanURL string, query []KeyValue, user, pass string, hasUser bool, err error) {
	rawURL := pickCurlURL(st)
	if rawURL == "" {
		return "", nil, "", "", false, errcode.New(errcode.APIClientInvalid, "curl command does not include a URL")
	}
	if hasMalformedScheme(rawURL) {
		return "", nil, "", "", false, errcode.New(errcode.APIClientInvalid, "curl URL has invalid scheme")
	}
	if !looksLikeURL(rawURL) && !hasLeadingDoubleSlash(rawURL) && !hasSchemeWithSlash(rawURL) && !hasLeadingTemplateSlashSlash(rawURL) && (looksLikeHostURL(rawURL) || firstSegmentHasAt(rawURL)) {
		rawURL = "https://" + rawURL
	}
	if err := validateNoCRLFNUL("URL", rawURL); err != nil {
		return "", nil, "", "", false, err
	}
	rawURL = stripInvisibleURLChars(rawURL, &st.warnings)
	cleanURL, query, user, pass, hasUser = splitCurlURL(rawURL, &st.warnings)
	if _, _, _, stillHas := extractURLUserinfo(cleanURL); stillHas {
		return "", nil, "", "", false, errcode.New(errcode.APIClientInvalid, "curl URL contains malformed authority")
	}
	if hasCurlStyleUserinfo(cleanURL) {
		return "", nil, "", "", false, errcode.New(errcode.APIClientInvalid, errURLUserinfoUnsupported)
	}
	return cleanURL, query, user, pass, hasUser, nil
}

func stripInvisibleURLChars(raw string, warnings *[]string) string {
	changed := false
	out := strings.Map(func(r rune) rune {
		if unicode.IsControl(r) || unicode.Is(unicode.Cf, r) {
			changed = true
			return -1
		}
		return r
	}, raw)
	if changed {
		*warnings = append(*warnings, "stripped invisible format/control characters from URL")
	}
	return out
}

func buildCurlAuth(st *curlState, userinfoUser, userinfoPass string, hasUserinfo bool) *Auth {
	if st.oauth2Bearer != "" {
		if st.hasBasicUser {
			st.extraSecrets = append(st.extraSecrets, st.basicUser)
		}
		if hasUserinfo && userinfoPass != "" {
			st.extraSecrets = append(st.extraSecrets, userinfoPass)
		}
		return &Auth{Type: AuthBearer, Token: st.oauth2Bearer}
	}
	if st.hasBasicUser {
		user, pass, _ := strings.Cut(st.basicUser, ":")
		if hasUserinfo && userinfoPass != "" {
			st.extraSecrets = append(st.extraSecrets, userinfoPass)
		}
		return &Auth{Type: AuthBasic, Username: user, Password: pass}
	}
	if hasUserinfo {
		return &Auth{Type: AuthBasic, Username: userinfoUser, Password: userinfoPass}
	}
	return nil
}

func validateCurlHeaderChars(headers []KeyValue) error {
	for _, h := range headers {
		if err := validateNoCRLFNUL("header name", h.Key); err != nil {
			return err
		}
		if err := validateNoCRLFNUL("header "+h.Key, h.Value); err != nil {
			return err
		}
	}
	return nil
}

func pickCurlURL(st *curlState) string {
	var schemeURLs, hostURLs []string
	if st.url != "" {
		if looksLikeURL(st.url) {
			schemeURLs = append(schemeURLs, st.url)
		} else {
			hostURLs = append(hostURLs, st.url)
		}
	}
	for _, p := range st.positionals {
		switch {
		case looksLikeURL(p):
			schemeURLs = append(schemeURLs, p)
		case looksLikeHostURL(p):
			hostURLs = append(hostURLs, p)
		}
	}
	if len(schemeURLs)+len(hostURLs) > 1 {
		st.warnings = append(st.warnings, "multiple URLs provided; using the first URL")
	}
	if len(schemeURLs) > 0 {
		return schemeURLs[0]
	}
	if len(hostURLs) > 0 {
		return hostURLs[0]
	}
	if len(st.positionals) > 0 {
		return st.positionals[0]
	}
	return ""
}

func splitCurlURL(raw string, warnings *[]string) (cleanURL string, query []KeyValue, user, pass string, hasUser bool) {
	stripped, user, pass, hasUser := extractURLUserinfo(raw)
	base, frag, hasFrag := strings.Cut(stripped, "#")
	pathPart, rawQ, hasQ := strings.Cut(base, "?")
	if hasQ && rawQ != "" {
		query = parseOrderedQuery(rawQ, warnings)
	}
	if hasFrag {
		pathPart += "#" + frag
	}
	return pathPart, query, user, pass, hasUser
}

func parseOrderedQuery(rawQuery string, warnings *[]string) []KeyValue {
	parts := strings.Split(rawQuery, "&")
	out := make([]KeyValue, 0, len(parts))
	for _, p := range parts {
		if p == "" {
			continue
		}
		kRaw, vRaw, _ := strings.Cut(p, "=")
		k := unescapeAndStripCRLF(kRaw, warnings)
		v := unescapeAndStripCRLF(vRaw, warnings)
		out = append(out, KeyValue{Key: k, Value: v})
	}
	return out
}

func unescapeAndStripCRLF(raw string, warnings *[]string) string {
	val, err := url.QueryUnescape(raw)
	if err != nil {
		val = raw
	}
	if !strings.ContainsAny(val, "\r\n\x00") {
		return val
	}
	*warnings = append(*warnings, "stripped CR/LF/NUL control characters from decoded query parameter")
	return strings.Map(func(r rune) rune {
		if r == '\r' || r == '\n' || r == 0 {
			return -1
		}
		return r
	}, val)
}

func assembleCurlHeaders(st *curlState) []KeyValue {
	headers := append([]KeyValue(nil), st.headers...)
	if st.jsonBody != "" {
		if !hasHeaderNamed(headers, "Content-Type") {
			headers = append(headers, KeyValue{Key: "Content-Type", Value: "application/json"})
		}
		if !hasHeaderNamed(headers, "Accept") {
			headers = append(headers, KeyValue{Key: "Accept", Value: "application/json"})
		}
	}
	if st.userAgent != "" {
		headers = append(headers, KeyValue{Key: "User-Agent", Value: st.userAgent})
	}
	if st.referer != "" {
		headers = append(headers, KeyValue{Key: "Referer", Value: st.referer})
	}
	if len(st.cookies) > 0 {
		headers = append(headers, KeyValue{Key: "Cookie", Value: strings.Join(st.cookies, "; ")})
	}
	return headers
}

func hasHeaderNamed(headers []KeyValue, name string) bool {
	for _, h := range headers {
		if strings.EqualFold(h.Key, name) {
			return true
		}
	}
	return false
}

func inferCurlMethod(st *curlState) string {
	if st.method != "" {
		return st.method
	}
	if st.head {
		return http.MethodHead
	}
	if st.forceGet {
		return http.MethodGet
	}
	if len(st.bodyItems) > 0 || len(st.formParts) > 0 || st.filePath != "" || st.jsonBody != "" {
		return http.MethodPost
	}
	return http.MethodGet
}

func assembleCurlBody(st *curlState, headers *[]KeyValue) (*Body, []KeyValue) {
	if st.forceGet {
		return nil, parseBodyItemsAsQuery(st.bodyItems, &st.warnings)
	}
	if st.jsonBody != "" {
		return &Body{Kind: BodyJSON, Text: st.jsonBody}, nil
	}
	if len(st.formParts) > 0 {
		return &Body{Kind: BodyMultipart, Multipart: st.formParts}, nil
	}
	if st.filePath != "" {
		return &Body{Kind: BodyFile, FilePath: st.filePath}, nil
	}
	if len(st.bodyItems) == 0 {
		return nil, nil
	}
	if hasURLEncodeItem(st.bodyItems) {
		return assembleURLEncodedBody(st.bodyItems, headers, &st.warnings), nil
	}
	rawItems := rawBodyItemVals(st.bodyItems)
	joined := strings.Join(rawItems, "&")
	kind := inferBodyKindFromHeaders(*headers, joined)
	if kind == BodyFormURLEncoded {
		return &Body{Kind: BodyFormURLEncoded, Form: parseDataAsQuery(rawItems)}, nil
	}
	return &Body{Kind: kind, Text: joined}, nil
}

func hasURLEncodeItem(items []curlBodyItem) bool {
	for _, it := range items {
		if it.urlEncode {
			return true
		}
	}
	return false
}

func rawBodyItemVals(items []curlBodyItem) []string {
	out := make([]string, len(items))
	for i, it := range items {
		out[i] = it.val
	}
	return out
}

func assembleURLEncodedBody(items []curlBodyItem, headers *[]KeyValue, warnings *[]string) *Body {
	if hasKeylessURLEncode(items) {
		encoded := encodeBodyItemsText(items, warnings)
		if !hasHeaderNamed(*headers, "Content-Type") {
			*headers = append(*headers, KeyValue{Key: "Content-Type", Value: "application/x-www-form-urlencoded"})
		}
		return &Body{Kind: BodyText, Text: encoded}
	}
	return &Body{Kind: BodyFormURLEncoded, Form: parseBodyItemsAsQuery(items, warnings)}
}

func hasKeylessURLEncode(items []curlBodyItem) bool {
	for _, it := range items {
		if !it.urlEncode || strings.HasPrefix(it.val, "@") {
			continue
		}
		if name, _, hasEq := strings.Cut(it.val, "="); !hasEq || name == "" {
			if !hasEq {
				if _, fileRef, hasAt := strings.Cut(it.val, "@"); hasAt && fileRef != "" {
					continue
				}
			}
			return true
		}
	}
	return false
}

func encodeBodyItemsText(items []curlBodyItem, warnings *[]string) string {
	parts := make([]string, 0, len(items))
	for _, it := range items {
		if !it.urlEncode {
			parts = append(parts, it.val)
			continue
		}
		if strings.HasPrefix(it.val, "@") {
			*warnings = append(*warnings, "file reference "+it.val+" was skipped; ParseCurl never reads files from disk")
			continue
		}
		name, val, hasEq := strings.Cut(it.val, "=")
		if hasEq {
			if name == "" {
				parts = append(parts, url.QueryEscape(val))
			} else {
				parts = append(parts, url.QueryEscape(name)+"="+url.QueryEscape(val))
			}
			continue
		}
		if _, fileRef, hasAt := strings.Cut(it.val, "@"); hasAt && fileRef != "" {
			*warnings = append(*warnings, "file reference @"+fileRef+" was skipped; ParseCurl never reads files from disk")
			continue
		}
		parts = append(parts, url.QueryEscape(it.val))
	}
	return strings.Join(parts, "&")
}

func parseBodyItemsAsQuery(items []curlBodyItem, warnings *[]string) []KeyValue {
	out := make([]KeyValue, 0, len(items))
	for _, it := range items {
		if it.urlEncode {
			out = append(out, parseURLEncodeItems([]string{it.val}, warnings)...)
			continue
		}
		out = append(out, parseDataAsQuery([]string{it.val})...)
	}
	return out
}

func parseURLEncodeItems(items []string, warnings *[]string) []KeyValue {
	out := make([]KeyValue, 0, len(items))
	for _, item := range items {
		if strings.HasPrefix(item, "@") {
			*warnings = append(*warnings, "file reference "+item+" was skipped; ParseCurl never reads files from disk")
			continue
		}
		name, val, hasEq := strings.Cut(item, "=")
		if hasEq {
			out = append(out, KeyValue{Key: name, Value: val})
			continue
		}
		if _, fileRef, hasAt := strings.Cut(item, "@"); hasAt && fileRef != "" {
			*warnings = append(*warnings, "file reference @"+fileRef+" was skipped; ParseCurl never reads files from disk")
			continue
		}
		out = append(out, KeyValue{Key: "", Value: item})
	}
	return out
}

func parseDataAsQuery(items []string) []KeyValue {
	var out []KeyValue
	for _, item := range items {
		for _, pair := range strings.Split(item, "&") {
			if pair == "" {
				continue
			}
			k, v, _ := strings.Cut(pair, "=")
			out = append(out, KeyValue{Key: k, Value: v})
		}
	}
	return out
}

func inferBodyKindFromHeaders(headers []KeyValue, bodyText string) string {
	for _, h := range headers {
		if !strings.EqualFold(h.Key, "Content-Type") {
			continue
		}
		ct := strings.ToLower(h.Value)
		switch {
		case strings.Contains(ct, "json"):
			return BodyJSON
		case strings.Contains(ct, "xml"):
			return BodyXML
		case strings.Contains(ct, "x-www-form-urlencoded"):
			return BodyFormURLEncoded
		default:
			return BodyText
		}
	}
	trimmed := strings.TrimSpace(bodyText)
	if (strings.HasPrefix(trimmed, "{") || strings.HasPrefix(trimmed, "[")) && json.Valid([]byte(trimmed)) {
		return BodyJSON
	}
	return BodyFormURLEncoded
}

// rawURLPath is the path exactly as written in rawURL. url.URL.EscapedPath
// would re-encode it (it drops "%41" back to "A" once the URL holds a "{{"),
// and u.Path is decoded.
func rawURLPath(rawURL string) string {
	rest := rawURL
	if i := strings.Index(rest, "//"); i >= 0 {
		rest = rest[i+2:]
	}
	// The authority ends at the first "/", "?" or "#" (an IPv6 zone such as
	// "[fe80::1%25en0]" would not survive a comparison with u.Host).
	end := strings.IndexAny(rest, "/?#")
	if end < 0 {
		return ""
	}
	rest = rest[end:]
	if end := strings.IndexAny(rest, "?#"); end >= 0 {
		rest = rest[:end]
	}
	return rest
}

func deriveRequestName(method, rawURL string) string {
	name := method + " request"
	if u, err := url.Parse(rawURL); err == nil && u.Host != "" {
		// The escaped path, as written: the Name must never show more than the
		// URL does (a decoded "%41KIA..." would unmask a redacted secret).
		p := strings.TrimSuffix(rawURLPath(rawURL), "/")
		if p == "" {
			name = method + " " + u.Host
		} else {
			name = method + " " + u.Host + p
		}
	}
	clean := strings.ToValidUTF8(name, "")
	clean = strings.Map(func(r rune) rune {
		if unicode.IsControl(r) || unicode.Is(unicode.Cf, r) {
			return -1
		}
		return r
	}, clean)
	runes := []rune(clean)
	if len(runes) > 128 {
		return string(runes[:128])
	}
	return clean
}

func dedupeWarnings(in []string) []string {
	if len(in) <= 1 {
		return in
	}
	seen := make(map[string]bool, len(in))
	out := make([]string, 0, len(in))
	for _, w := range in {
		if !seen[w] {
			seen[w] = true
			out = append(out, w)
		}
	}
	return out
}
