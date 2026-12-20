package apiclient

import (
	"fmt"
	"strconv"
	"strings"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

const (
	curlSpecMethod        = "method"
	curlSpecHeader        = "header"
	curlSpecData          = "data"
	curlSpecDataBinary    = "data_binary"
	curlSpecDataURLEncode = "data_urlencode"
	curlSpecJSON          = "json"
	curlSpecURLQuery      = "url_query"
	curlSpecForm          = "form"
	curlSpecUser          = "user"
	curlSpecBearerFlag    = "bearer_flag"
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

type curlBodyItem struct {
	val       string
	urlEncode bool
}

type curlState struct {
	method        string
	url           string
	positionals   []string
	headers       []KeyValue
	bodyItems     []curlBodyItem
	urlQueryItems []string
	jsonBody      string
	formParts     []MultipartPart
	filePath      string
	basicUser     string
	hasBasicUser  bool
	oauth2Bearer  string
	cookies       []string
	userAgent     string
	referer       string
	head          bool
	forceGet      bool
	followRedir   *bool
	verifyTLS     *bool
	timeoutSecs   int
	droppedFlags  []string
	warnings      []string
	extraSecrets  []string
	laterURL      []bool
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
	return finalizeCurlSecrets(&req, st.droppedFlags, dedupeWarnings(st.warnings), st.extraSecrets), nil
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
	if !strings.HasPrefix(first, "-") && !looksLikeURL(first) && !hasLeadingDoubleSlash(first) && !hasSchemeWithSlash(first) && !hasLeadingTemplateSlashSlash(first) && !firstSegmentHasAt(first) && !looksLikeHostURL(first) {
		return nil, errcode.New(errcode.APIClientInvalid, "command must start with curl or a URL/flag")
	}
	return tokens, nil
}

func looksLikeURL(s string) bool {
	lower := strings.ToLower(s)
	return strings.HasPrefix(lower, "http://") || strings.HasPrefix(lower, "https://")
}

func looksLikeHostURL(s string) bool {
	if s == "" || strings.ContainsAny(s, " \t\r\n") || hasMalformedScheme(s) {
		return false
	}
	if strings.HasPrefix(s, "localhost") {
		return true
	}
	host, _, _ := strings.Cut(s, "/")
	return strings.Contains(host, ".") || strings.Contains(host, ":")
}

func parseCurlTokens(tokens []string) (*curlState, error) {
	laterURL := make([]bool, len(tokens))
	for i := len(tokens) - 1; i >= 0; i-- {
		hasHere := looksLikeURL(tokens[i]) || looksLikeHostURL(tokens[i])
		if i+1 < len(tokens) {
			laterURL[i] = hasHere || laterURL[i+1]
		} else {
			laterURL[i] = hasHere
		}
	}
	st := &curlState{laterURL: laterURL}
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
	tok := tokens[idx]
	if strings.HasPrefix(tok, "--") {
		return st.applyLongFlag(tokens, idx)
	}
	return st.applyShortFlags(tokens, idx)
}

func (st *curlState) applyLongFlag(tokens []string, idx int) (int, error) {
	flag, inlineVal, hasInline := splitLongFlag(tokens[idx])
	if st.applyBoolFlag(flag) {
		return 0, nil
	}
	if spec, ok := lookupValueFlag(flag); ok {
		val, consumed, err := resolveFlagValue(flag, inlineVal, hasInline, tokens, idx)
		if err != nil {
			return 0, err
		}
		st.applyValueFlag(spec, val)
		return consumed, nil
	}
	return st.dropUnknownLongFlag(flag, inlineVal, hasInline, tokens, idx), nil
}

func (st *curlState) dropUnknownLongFlag(flag, inlineVal string, hasInline bool, tokens []string, idx int) int {
	st.droppedFlags = append(st.droppedFlags, flag)
	if isOutputUploadFlag(flag) {
		st.warnings = append(st.warnings, "dropped output/upload flag "+flag)
	}
	if isSkippedValueLongFlag(flag) {
		return st.consumeSkippedLongFlag(flag, inlineVal, hasInline, tokens, idx)
	}
	// Ambiguous unknown long flag without '=': if the next token does not start
	// with '-', has no URL scheme, and another URL exists later in the command,
	// consume and drop it with a warning so it cannot become the draft URL.
	if !hasInline && idx+1 < len(tokens) && !strings.HasPrefix(tokens[idx+1], "-") && !looksLikeURL(tokens[idx+1]) && idx+2 < len(st.laterURL) && st.laterURL[idx+2] {
		st.warnings = append(st.warnings, "dropped unknown flag argument after "+flag)
		return 1
	}
	return 0
}

func (st *curlState) consumeSkippedLongFlag(flag, inlineVal string, hasInline bool, tokens []string, idx int) int {
	if hasInline {
		if isSecretSkippedFlag(flag) {
			st.extraSecrets = append(st.extraSecrets, inlineVal)
		}
		return 0
	}
	if idx+1 < len(tokens) {
		if isSecretSkippedFlag(flag) {
			st.extraSecrets = append(st.extraSecrets, tokens[idx+1])
		}
		return 1
	}
	return 0
}

func (st *curlState) applyShortFlags(tokens []string, idx int) (int, error) {
	tok := tokens[idx]
	for j, r := range tok[1:] {
		if r == '=' {
			return 0, nil
		}
		short := "-" + string(r)
		// The real byte width: an invalid byte ranges as U+FFFD, whose
		// RuneLen (3) is longer than the one byte it came from.
		_, w := utf8.DecodeRuneInString(tok[1+j:])
		rest := tok[1+j+w:]
		if st.applyBoolFlag(short) {
			continue
		}
		if spec, ok := lookupValueFlag(short); ok {
			val, consumed, err := resolveFlagValue(short, rest, rest != "", tokens, idx)
			if err != nil {
				return 0, err
			}
			st.applyValueFlag(spec, val)
			return consumed, nil
		}
		if isSkippedValueShortFlag(short) {
			return st.consumeSkippedShortFlag(short, rest, tokens, idx), nil
		}
		if !st.recordDroppedShortFlag(short, rest) {
			return 0, nil
		}
	}
	return 0, nil
}

func (st *curlState) recordDroppedShortFlag(short, rest string) bool {
	st.droppedFlags = append(st.droppedFlags, short)
	if isOutputUploadFlag(short) {
		st.warnings = append(st.warnings, "dropped output/upload flag "+short)
	}
	return isSkippedBoolShortFlag(short) || allRemainingAreKnownBools(rest)
}

func (st *curlState) consumeSkippedShortFlag(short, rest string, tokens []string, idx int) int {
	st.droppedFlags = append(st.droppedFlags, short)
	if isOutputUploadFlag(short) {
		st.warnings = append(st.warnings, "dropped output/upload flag "+short)
	}
	if rest != "" {
		if isSecretSkippedFlag(short) {
			st.extraSecrets = append(st.extraSecrets, rest)
		}
		return 0
	}
	if idx+1 < len(tokens) {
		if isSecretSkippedFlag(short) {
			st.extraSecrets = append(st.extraSecrets, tokens[idx+1])
		}
		return 1
	}
	return 0
}

func resolveFlagValue(flag, inlineVal string, hasInline bool, tokens []string, idx int) (string, int, error) {
	if hasInline {
		return inlineVal, 0, nil
	}
	if idx+1 >= len(tokens) {
		return "", 0, errcode.New(errcode.APIClientInvalid, fmt.Sprintf("flag %s requires a value", flag))
	}
	return tokens[idx+1], 1, nil
}

func splitLongFlag(tok string) (flag, val string, hasVal bool) {
	if eq := strings.IndexByte(tok, '='); eq >= 0 {
		return tok[:eq], tok[eq+1:], true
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
		st.warnings = append(st.warnings, "TLS certificate verification is disabled (verify_tls=false); this is insecure")
	case "--compressed":
	default:
		return false
	}
	return true
}

func (st *curlState) applyValueFlag(spec, val string) {
	switch spec {
	case curlSpecMethod:
		st.method = strings.ToUpper(strings.TrimSpace(val))
	case curlSpecHeader:
		st.addHeader(val)
	case curlSpecData, curlSpecDataBinary:
		if !st.captureFileRef(val) {
			st.bodyItems = append(st.bodyItems, curlBodyItem{val: val})
		}
	case curlSpecDataURLEncode:
		st.bodyItems = append(st.bodyItems, curlBodyItem{val: val, urlEncode: true})
	case curlSpecJSON:
		if !st.captureFileRef(val) {
			st.jsonBody = val
		}
	case curlSpecURLQuery:
		st.urlQueryItems = append(st.urlQueryItems, val)
	case curlSpecForm:
		st.addFormPart(val)
	default:
		st.applyMetaFlag(spec, val)
	}
}

func (st *curlState) captureFileRef(val string) bool {
	if !strings.HasPrefix(val, "@") || len(val) <= 1 {
		return false
	}
	st.filePath = val[1:]
	st.warnings = append(st.warnings, fmt.Sprintf("file reference @%s was kept as a path only; ParseCurl never reads files from disk", val[1:]))
	return true
}

func (st *curlState) applyMetaFlag(spec, val string) {
	switch spec {
	case curlSpecUser:
		st.basicUser = val
		st.hasBasicUser = true
	case curlSpecBearerFlag:
		st.oauth2Bearer = val
	case curlSpecCookie:
		if !strings.Contains(val, "=") {
			st.warnings = append(st.warnings, "cookie file not read; ParseCurl never reads files from disk")
			return
		}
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
		if st.url != "" {
			st.warnings = append(st.warnings, "multiple URLs provided; using the first URL")
			return
		}
		st.url = val
	}
}

func (st *curlState) addHeader(raw string) {
	trimmed := strings.TrimSpace(raw)
	if strings.HasPrefix(trimmed, "@") {
		st.warnings = append(st.warnings, fmt.Sprintf("header file reference %s was skipped; ParseCurl never reads files from disk", trimmed))
		return
	}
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
		st.warnings = append(st.warnings, fmt.Sprintf("file reference @%s was kept as a path only; ParseCurl never reads files from disk", val[1:]))
		return
	}
	st.formParts = append(st.formParts, MultipartPart{Name: name, Value: val})
}
