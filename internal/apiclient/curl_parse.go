package apiclient

import (
	"fmt"
	"net/http"
	"net/url"
	"strconv"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

const (
	curlSpecMethod        = "method"
	curlSpecHeader        = "header"
	curlSpecData          = "data"
	curlSpecDataBinary    = "data_binary"
	curlSpecDataURLEncode = "data_urlencode"
	curlSpecForm          = "form"
	curlSpecUser          = "user"
	curlSpecCookie        = "cookie"
	curlSpecUserAgent     = "user_agent"
	curlSpecReferer       = "referer"
	curlSpecMaxTime       = "max_time"
	curlSpecURL           = "url"
)

// PendingSecret identifies a secret-looking value extracted from a curl command
// that was replaced by a {{variable_name}} placeholder. It never holds the value.
type PendingSecret struct {
	VariableName string
	Source       string
}

// ParseCurlResult is the draft request produced by ParseCurl.
type ParseCurlResult struct {
	Request        Request
	PendingSecrets []PendingSecret
	DroppedFlags   []string
	Warnings       []string
}

type curlState struct {
	method       string
	url          string
	positionals  []string
	headers      []KeyValue
	dataItems    []string
	urlencItems  []string
	formParts    []MultipartPart
	filePath     string
	basicUser    string
	hasBasicUser bool
	cookies      []string
	userAgent    string
	referer      string
	head         bool
	forceGet     bool
	followRedir  *bool
	verifyTLS    *bool
	timeoutSecs  int
	droppedFlags []string
	warnings     []string
}

// ParseCurl parses a curl command string as plain data without executing a shell.
func (s *Service) ParseCurl(raw string) (ParseCurlResult, error) {
	return ParseCurl(raw)
}

// ParseCurl parses a curl command string as plain data without executing a shell.
// Unknown flags are dropped and listed in DroppedFlags without values;
// secret-looking values become {{var}} placeholders with PendingSecrets entries.
func ParseCurl(raw string) (ParseCurlResult, error) {
	tokens, err := tokenizeCurl(raw)
	if err != nil {
		return ParseCurlResult{}, err
	}
	tokens, err = consumeCurlPrefix(tokens)
	if err != nil {
		return ParseCurlResult{}, err
	}
	st, err := parseCurlTokens(tokens)
	if err != nil {
		return ParseCurlResult{}, err
	}
	req, err := buildDraftRequest(st)
	if err != nil {
		return ParseCurlResult{}, err
	}
	return finalizeCurlSecrets(&req, st.droppedFlags, st.warnings), nil
}

func consumeCurlPrefix(tokens []string) ([]string, error) {
	if len(tokens) == 0 {
		return nil, errcode.New(errcode.APIClientInvalid, "curl command is empty")
	}
	first := tokens[0]
	if first == "curl" {
		if len(tokens) == 1 {
			return nil, errcode.New(errcode.APIClientInvalid, "curl command has no URL or flags")
		}
		return tokens[1:], nil
	}
	if !strings.HasPrefix(first, "-") && !looksLikeURL(first) {
		return nil, errcode.New(errcode.APIClientInvalid, "command must start with curl or a URL/flag")
	}
	return tokens, nil
}

func looksLikeURL(s string) bool {
	lower := strings.ToLower(s)
	return strings.HasPrefix(lower, "http://") || strings.HasPrefix(lower, "https://")
}

func parseCurlTokens(tokens []string) (*curlState, error) {
	st := &curlState{}
	for i := 0; i < len(tokens); i++ {
		tok := tokens[i]
		if !strings.HasPrefix(tok, "-") || tok == "-" {
			st.positionals = append(st.positionals, tok)
			continue
		}
		if tok == "--" {
			st.positionals = append(st.positionals, tokens[i+1:]...)
			break
		}
		consumed, err := st.applyFlag(tokens, i)
		if err != nil {
			return nil, err
		}
		i += consumed
	}
	return st, nil
}

func (st *curlState) applyFlag(tokens []string, idx int) (int, error) {
	flag, inlineVal, hasInline := splitFlagAndValue(tokens[idx])
	if st.applyBoolFlag(flag) {
		return 0, nil
	}
	spec, ok := lookupValueFlag(flag)
	if !ok {
		st.droppedFlags = append(st.droppedFlags, flag)
		return 0, nil
	}
	val := inlineVal
	consumed := 0
	if !hasInline {
		if idx+1 >= len(tokens) {
			return 0, errcode.New(errcode.APIClientInvalid, fmt.Sprintf("flag %s requires a value", flag))
		}
		val = tokens[idx+1]
		consumed = 1
	}
	st.applyValueFlag(spec, val)
	return consumed, nil
}

func splitFlagAndValue(tok string) (flag, val string, hasVal bool) {
	if strings.HasPrefix(tok, "--") {
		if eq := strings.IndexByte(tok, '='); eq >= 0 {
			return tok[:eq], tok[eq+1:], true
		}
		return tok, "", false
	}
	if len(tok) > 2 {
		short := tok[:2]
		if _, ok := lookupValueFlag(short); ok {
			return short, tok[2:], true
		}
	}
	return tok, "", false
}

func (st *curlState) applyBoolFlag(flag string) bool {
	bTrue := true
	bFalse := false
	switch flag {
	case "-I", "--head":
		st.head = true
	case "-G", "--get":
		st.forceGet = true
	case "-L", "--location":
		st.followRedir = &bTrue
	case "-k", "--insecure":
		st.verifyTLS = &bFalse
	case "--compressed":
		// Accepted and handled transparently by HTTP transport.
	default:
		return false
	}
	return true
}

func lookupValueFlag(flag string) (string, bool) {
	if spec, ok := lookupDataFlag(flag); ok {
		return spec, true
	}
	return lookupMetaFlag(flag)
}

func lookupDataFlag(flag string) (string, bool) {
	switch flag {
	case "-d", "--data", "--data-raw", "--data-ascii":
		return curlSpecData, true
	case "--data-binary":
		return curlSpecDataBinary, true
	case "--data-urlencode":
		return curlSpecDataURLEncode, true
	case "-F", "--form", "--form-string":
		return curlSpecForm, true
	default:
		return "", false
	}
}

func lookupMetaFlag(flag string) (string, bool) {
	switch flag {
	case "-X", "--request":
		return curlSpecMethod, true
	case "-H", "--header":
		return curlSpecHeader, true
	case "-u", "--user":
		return curlSpecUser, true
	case "-b", "--cookie":
		return curlSpecCookie, true
	case "-A", "--user-agent":
		return curlSpecUserAgent, true
	case "-e", "--referer":
		return curlSpecReferer, true
	case "-m", "--max-time":
		return curlSpecMaxTime, true
	case "--url":
		return curlSpecURL, true
	default:
		return "", false
	}
}

func (st *curlState) applyValueFlag(spec, val string) {
	switch spec {
	case curlSpecMethod:
		st.method = strings.ToUpper(strings.TrimSpace(val))
	case curlSpecHeader:
		st.addHeader(val)
	case curlSpecData:
		st.dataItems = append(st.dataItems, val)
	case curlSpecDataBinary:
		if strings.HasPrefix(val, "@") && len(val) > 1 {
			st.filePath = val[1:]
		} else {
			st.dataItems = append(st.dataItems, val)
		}
	case curlSpecDataURLEncode:
		st.urlencItems = append(st.urlencItems, val)
	case curlSpecForm:
		st.addFormPart(val)
	default:
		st.applyMetaFlag(spec, val)
	}
}

func (st *curlState) applyMetaFlag(spec, val string) {
	switch spec {
	case curlSpecUser:
		st.basicUser = val
		st.hasBasicUser = true
	case curlSpecCookie:
		st.cookies = append(st.cookies, val)
	case curlSpecUserAgent:
		st.userAgent = val
	case curlSpecReferer:
		st.referer = val
	case curlSpecMaxTime:
		secs, err := strconv.ParseFloat(strings.TrimSpace(val), 64)
		if err == nil && secs > 0 {
			st.timeoutSecs = max(int(secs), 1)
		}
	case curlSpecURL:
		st.url = val
	}
}

func (st *curlState) addHeader(raw string) {
	colon := strings.IndexByte(raw, ':')
	if colon < 0 {
		return
	}
	key := strings.TrimSpace(raw[:colon])
	if key == "" {
		return
	}
	val := strings.TrimSpace(raw[colon+1:])
	st.headers = append(st.headers, KeyValue{Key: key, Value: val})
}

func (st *curlState) addFormPart(raw string) {
	eq := strings.IndexByte(raw, '=')
	if eq <= 0 {
		return
	}
	name := raw[:eq]
	val := raw[eq+1:]
	if strings.HasPrefix(val, "@") && len(val) > 1 {
		st.formParts = append(st.formParts, MultipartPart{Name: name, FilePath: val[1:]})
		return
	}
	st.formParts = append(st.formParts, MultipartPart{Name: name, Value: val})
}

func buildDraftRequest(st *curlState) (Request, error) {
	rawURL := pickCurlURL(st)
	if rawURL == "" {
		return Request{}, errcode.New(errcode.APIClientInvalid, "curl command does not include a URL")
	}
	cleanURL, queryParams := splitCurlURLQuery(rawURL)
	headers := assembleCurlHeaders(st)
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
	var auth *Auth
	if st.hasBasicUser {
		user, pass, _ := strings.Cut(st.basicUser, ":")
		auth = &Auth{Type: AuthBasic, Username: user, Password: pass}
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

func pickCurlURL(st *curlState) string {
	if st.url != "" {
		return st.url
	}
	for _, p := range st.positionals {
		if looksLikeURL(p) {
			return p
		}
	}
	if len(st.positionals) > 0 {
		return st.positionals[len(st.positionals)-1]
	}
	return ""
}

func splitCurlURLQuery(raw string) (string, []KeyValue) {
	u, err := url.Parse(raw)
	if err != nil || u.RawQuery == "" {
		return raw, nil
	}
	parsed, err := url.ParseQuery(u.RawQuery)
	if err != nil {
		return raw, nil
	}
	var query []KeyValue
	for k, vals := range parsed {
		for _, v := range vals {
			query = append(query, KeyValue{Key: k, Value: v})
		}
	}
	u.RawQuery = ""
	return u.String(), query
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
	kind := inferBodyKindFromHeaders(headers)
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

func inferBodyKindFromHeaders(headers []KeyValue) string {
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
		}
	}
	return BodyText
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
