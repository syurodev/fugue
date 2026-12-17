package apiclient

import (
	"encoding/json"
	"net/http"
	"net/url"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

func buildDraftRequest(st *curlState) (Request, error) {
	rawURL := pickCurlURL(st)
	if rawURL == "" {
		return Request{}, errcode.New(errcode.APIClientInvalid, "curl command does not include a URL")
	}
	if !looksLikeURL(rawURL) && looksLikeHostURL(rawURL) {
		rawURL = "https://" + rawURL
	}
	if err := validateNoCRLFNUL("URL", rawURL); err != nil {
		return Request{}, err
	}
	cleanURL, queryParams, userinfoUser, userinfoPass, hasUserinfo := splitCurlURL(rawURL)
	headers := assembleCurlHeaders(st)
	if err := validateCurlHeaderChars(headers); err != nil {
		return Request{}, err
	}
	method := inferCurlMethod(st)
	body, queryExtra := assembleCurlBody(st, headers)
	queryParams = append(queryParams, queryExtra...)

	var settings *HTTPSettings
	if st.followRedir != nil || st.verifyTLS != nil || st.timeoutSecs > 0 {
		settings = &HTTPSettings{
			TimeoutSeconds:  st.timeoutSecs,
			FollowRedirects: st.followRedir,
			VerifyTLS:       st.verifyTLS,
		}
	}
	auth := buildCurlAuth(st, userinfoUser, userinfoPass, hasUserinfo)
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

func buildCurlAuth(st *curlState, userinfoUser, userinfoPass string, hasUserinfo bool) *Auth {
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
	var urls []string
	if st.url != "" {
		urls = append(urls, st.url)
	}
	for _, p := range st.positionals {
		if looksLikeURL(p) || looksLikeHostURL(p) {
			urls = append(urls, p)
		}
	}
	if len(urls) > 1 {
		st.warnings = append(st.warnings, "multiple URLs provided; using the first URL")
	}
	if len(urls) > 0 {
		return urls[0]
	}
	if len(st.positionals) > 0 {
		return st.positionals[0]
	}
	return ""
}

func splitCurlURL(raw string) (cleanURL string, query []KeyValue, user, pass string, hasUser bool) {
	u, err := url.Parse(raw)
	if err != nil {
		return raw, nil, "", "", false
	}
	if u.User != nil {
		hasUser = true
		user = u.User.Username()
		pass, _ = u.User.Password()
		u.User = nil
	}
	if u.RawQuery != "" {
		query = parseOrderedQuery(u.RawQuery)
		u.RawQuery = ""
	}
	return u.String(), query, user, pass, hasUser
}

func parseOrderedQuery(rawQuery string) []KeyValue {
	parts := strings.Split(rawQuery, "&")
	out := make([]KeyValue, 0, len(parts))
	for _, p := range parts {
		if p == "" {
			continue
		}
		kRaw, vRaw, _ := strings.Cut(p, "=")
		k, kErr := url.QueryUnescape(kRaw)
		if kErr != nil {
			k = kRaw
		}
		v, vErr := url.QueryUnescape(vRaw)
		if vErr != nil {
			v = vRaw
		}
		out = append(out, KeyValue{Key: k, Value: v})
	}
	return out
}

func assembleCurlHeaders(st *curlState) []KeyValue {
	headers := append([]KeyValue(nil), st.headers...)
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
	if len(st.dataItems) > 0 || len(st.urlencItems) > 0 || len(st.formParts) > 0 || st.filePath != "" {
		return http.MethodPost
	}
	return http.MethodGet
}

func assembleCurlBody(st *curlState, headers []KeyValue) (*Body, []KeyValue) {
	if st.forceGet {
		return nil, parseDataAsQuery(append(st.dataItems, st.urlencItems...))
	}
	if len(st.formParts) > 0 {
		return &Body{Kind: BodyMultipart, Multipart: st.formParts}, nil
	}
	if st.filePath != "" {
		return &Body{Kind: BodyFile, FilePath: st.filePath}, nil
	}
	if len(st.urlencItems) > 0 {
		return &Body{Kind: BodyFormURLEncoded, Form: parseDataAsQuery(st.urlencItems)}, nil
	}
	if len(st.dataItems) == 0 {
		return nil, nil
	}
	joined := strings.Join(st.dataItems, "&")
	kind := inferBodyKindFromHeaders(headers, joined)
	if kind == BodyFormURLEncoded {
		return &Body{Kind: BodyFormURLEncoded, Form: parseDataAsQuery(st.dataItems)}, nil
	}
	return &Body{Kind: kind, Text: joined}, nil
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

func deriveRequestName(method, rawURL string) string {
	u, err := url.Parse(rawURL)
	if err != nil || u.Host == "" {
		return method + " request"
	}
	p := strings.TrimSuffix(u.Path, "/")
	if p == "" {
		return method + " " + u.Host
	}
	return method + " " + u.Host + p
}
