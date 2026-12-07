package workitems

import (
	"net/url"
	"regexp"
	"strings"
	"unicode"
)

// MatchKind identifies whether a detected key came from a bare key or a Jira browse URL.
type MatchKind string

const (
	// MatchKindKey identifies a bare Jira key match.
	MatchKindKey MatchKind = "key"
	// MatchKindURL identifies a Jira browse URL match on a configured site.
	MatchKindURL MatchKind = "url"
)

// KeyMatch is a single Jira key or browse URL found in text.
type KeyMatch struct {
	Key     string
	Project string
	Site    string
	Kind    MatchKind
}

var (
	keyPrefixRegexp     = regexp.MustCompile(`^[A-Z][A-Z0-9]{0,5}$`)
	localKeyNumberRegex = regexp.MustCompile(`^[1-9][0-9]{0,6}$`)
	jiraKeyExact        = regexp.MustCompile(`^[A-Z][A-Z0-9_]{1,9}-[1-9][0-9]{0,6}$`)
	jiraKeySearch       = regexp.MustCompile(`[A-Z][A-Z0-9_]{1,9}-[1-9][0-9]{0,6}`)
	browseURLSearch     = regexp.MustCompile(`https://([A-Za-z0-9.-]+)/browse/([A-Z][A-Z0-9_]{1,9}-[1-9][0-9]{0,6})`)
)

// ValidateKeyPrefix checks that prefix matches [A-Z][A-Z0-9]{0,5}.
func ValidateKeyPrefix(prefix string) error {
	if !keyPrefixRegexp.MatchString(prefix) {
		return errInvalidKey("key prefix must match [A-Z][A-Z0-9]{0,5}")
	}
	return nil
}

// ValidateJiraKey checks that key matches [A-Z][A-Z0-9_]{1,9}-[1-9][0-9]{0,6}.
func ValidateJiraKey(key string) error {
	if !jiraKeyExact.MatchString(key) {
		return errInvalidKey("jira key must match [A-Z][A-Z0-9_]{1,9}-[1-9][0-9]{0,6}")
	}
	return nil
}

// ValidateLocalKey checks that key has the form <prefix>-<N>, where prefix
// satisfies ValidateKeyPrefix (1–6 characters, e.g. "F" or "WRK") and N is a
// positive integer without leading zeroes.
func ValidateLocalKey(key string) error {
	idx := strings.LastIndexByte(key, '-')
	if idx <= 0 || idx == len(key)-1 {
		return errInvalidKey("local work item key must be <PREFIX>-<N>")
	}
	if err := ValidateKeyPrefix(key[:idx]); err != nil {
		return err
	}
	if !localKeyNumberRegex.MatchString(key[idx+1:]) {
		return errInvalidKey("local work item key number must be a positive integer without leading zeroes")
	}
	return nil
}

// ValidateItemKey accepts either a Jira key or a local work item board key.
func ValidateItemKey(key string) error {
	if ValidateJiraKey(key) == nil || ValidateLocalKey(key) == nil {
		return nil
	}
	return errInvalidKey("work item key must be a valid Jira key or local item key")
}

// DefaultKeyPrefix derives the default uppercase initials prefix (at most 6
// characters) from workspaceName per workspace §5.2.
func DefaultKeyPrefix(workspaceName string) string {
	words := strings.FieldsFunc(workspaceName, func(r rune) bool {
		return !unicode.IsLetter(r) && !unicode.IsDigit(r)
	})
	var b strings.Builder
	for _, w := range words {
		if b.Len() >= 6 {
			break
		}
		if ch, ok := firstPrefixChar(w, b.Len() == 0); ok {
			b.WriteRune(ch)
		}
	}
	if b.Len() == 0 {
		return "WRK"
	}
	return b.String()
}

func firstPrefixChar(word string, first bool) (rune, bool) {
	for _, r := range word {
		up := foldLatinUpper(r)
		if up >= 'A' && up <= 'Z' {
			return up, true
		}
		if !first && up >= '0' && up <= '9' {
			return up, true
		}
	}
	return 0, false
}

func foldLatinUpper(r rune) rune {
	if r <= unicode.MaxASCII {
		return unicode.ToUpper(r)
	}
	switch r {
	case 'đ', 'Đ':
		return 'D'
	case 'á', 'à', 'ả', 'ã', 'ạ', 'ă', 'ắ', 'ằ', 'ẳ', 'ẵ', 'ặ', 'â', 'ấ', 'ầ', 'ẩ', 'ẫ', 'ậ',
		'Á', 'À', 'Ả', 'Ã', 'Ạ', 'Ă', 'Ắ', 'Ằ', 'Ẳ', 'Ẵ', 'Ặ', 'Â', 'Ấ', 'Ầ', 'Ẩ', 'Ẫ', 'Ậ':
		return 'A'
	case 'é', 'è', 'ẻ', 'ẽ', 'ẹ', 'ê', 'ế', 'ề', 'ể', 'ễ', 'ệ',
		'É', 'È', 'Ẻ', 'Ẽ', 'Ẹ', 'Ê', 'Ế', 'Ề', 'Ể', 'Ễ', 'Ệ':
		return 'E'
	case 'í', 'ì', 'ỉ', 'ĩ', 'ị', 'Í', 'Ì', 'Ỉ', 'Ĩ', 'Ị':
		return 'I'
	case 'ó', 'ò', 'ỏ', 'õ', 'ọ', 'ô', 'ố', 'ồ', 'ổ', 'ỗ', 'ộ', 'ơ', 'ớ', 'ờ', 'ở', 'ỡ', 'ợ',
		'Ó', 'Ò', 'Ỏ', 'Õ', 'Ọ', 'Ô', 'Ố', 'Ồ', 'Ổ', 'Ỗ', 'Ộ', 'Ơ', 'Ớ', 'Ờ', 'Ở', 'Ỡ', 'Ợ':
		return 'O'
	case 'ú', 'ù', 'ủ', 'ũ', 'ụ', 'ư', 'ứ', 'ừ', 'ử', 'ữ', 'ự',
		'Ú', 'Ù', 'Ủ', 'Ũ', 'Ụ', 'Ư', 'Ứ', 'Ừ', 'Ử', 'Ữ', 'Ự':
		return 'U'
	case 'ý', 'ỳ', 'ỷ', 'ỹ', 'ỵ', 'Ý', 'Ỳ', 'Ỷ', 'Ỹ', 'Ỵ':
		return 'Y'
	default:
		return 0
	}
}

func isBareHost(s string) bool {
	if s == "" || strings.ContainsAny(s, " \t\r\n/?#@:") {
		return false
	}
	if strings.HasPrefix(s, ".") || strings.HasSuffix(s, ".") {
		return false
	}
	u, err := url.Parse("https://" + s)
	return err == nil && u.Host == s && u.Hostname() == s
}

// ParseBrowseURL extracts (site, key) from a Jira browse URL
// (https://<site>/browse/<KEY>).
func ParseBrowseURL(raw string) (site, key string, ok bool) {
	u, err := url.Parse(strings.TrimSpace(raw))
	if err != nil || u.Scheme != "https" {
		return "", "", false
	}
	host := strings.ToLower(u.Hostname())
	if !isBareHost(host) || u.Port() != "" {
		return "", "", false
	}
	trimmed := strings.Trim(u.Path, "/")
	const prefix = "browse/"
	if !strings.HasPrefix(trimmed, prefix) {
		return "", "", false
	}
	candidate := strings.TrimPrefix(trimmed, prefix)
	if strings.Contains(candidate, "/") || !jiraKeyExact.MatchString(candidate) {
		return "", "", false
	}
	return host, candidate, true
}

// ProjectFromKey extracts the project prefix from a validated Jira key.
func ProjectFromKey(key string) string {
	idx := strings.IndexByte(key, '-')
	if idx <= 0 {
		return ""
	}
	return key[:idx]
}

// KnownProjects tracks the set of known Jira project prefixes (§5.1).
type KnownProjects struct {
	set map[string]struct{}
}

// NewKnownProjects constructs a KnownProjects set from initial project prefixes.
func NewKnownProjects(projects ...string) *KnownProjects {
	s := make(map[string]struct{}, len(projects))
	for _, p := range projects {
		if p != "" {
			s[p] = struct{}{}
		}
	}
	return &KnownProjects{set: s}
}

// Add inserts a project prefix into the known set.
func (k *KnownProjects) Add(project string) {
	if k == nil || project == "" {
		return
	}
	if k.set == nil {
		k.set = make(map[string]struct{})
	}
	k.set[project] = struct{}{}
}

// Has reports whether project is in the known set.
func (k *KnownProjects) Has(project string) bool {
	if k == nil || len(k.set) == 0 {
		return false
	}
	_, ok := k.set[project]
	return ok
}

type textSpan struct{ start, end int }

// DetectKeys scans text for Jira browse URLs on configuredSites and bare Jira
// keys whose project prefix is in known (§5.1). Matching a browse URL on a
// configured site adds its project to known.
func DetectKeys(text string, known *KnownProjects, configuredSites []string) []KeyMatch {
	if text == "" {
		return nil
	}
	siteSet := buildSiteSet(configuredSites)
	out, urlSpans := detectBrowseURLs(text, known, siteSet)
	return append(out, detectBareKeys(text, known, urlSpans)...)
}

func buildSiteSet(sites []string) map[string]struct{} {
	out := make(map[string]struct{}, len(sites))
	for _, s := range sites {
		if s != "" {
			out[strings.ToLower(s)] = struct{}{}
		}
	}
	return out
}

func detectBrowseURLs(text string, known *KnownProjects, siteSet map[string]struct{}) ([]KeyMatch, []textSpan) {
	var out []KeyMatch
	var spans []textSpan
	for _, loc := range browseURLSearch.FindAllStringSubmatchIndex(text, -1) {
		site := strings.ToLower(text[loc[2]:loc[3]])
		key := text[loc[4]:loc[5]]
		if _, ok := siteSet[site]; !ok || !isTokenBoundary(text, loc[0], loc[1]) {
			continue
		}
		proj := ProjectFromKey(key)
		known.Add(proj)
		spans = append(spans, textSpan{start: loc[0], end: loc[1]})
		out = append(out, KeyMatch{Key: key, Project: proj, Site: site, Kind: MatchKindURL})
	}
	return out, spans
}

func detectBareKeys(text string, known *KnownProjects, urlSpans []textSpan) []KeyMatch {
	var out []KeyMatch
	for _, loc := range jiraKeySearch.FindAllStringIndex(text, -1) {
		if overlapsAny(loc[0], loc[1], urlSpans) || !isTokenBoundary(text, loc[0], loc[1]) {
			continue
		}
		key := text[loc[0]:loc[1]]
		proj := ProjectFromKey(key)
		if !known.Has(proj) {
			continue
		}
		out = append(out, KeyMatch{Key: key, Project: proj, Kind: MatchKindKey})
	}
	return out
}

func isTokenBoundary(s string, start, end int) bool {
	if start > 0 && isIdentChar(s[start-1]) {
		return false
	}
	if end < len(s) && isIdentChar(s[end]) {
		return false
	}
	return true
}

func isIdentChar(b byte) bool {
	return (b >= 'A' && b <= 'Z') || (b >= 'a' && b <= 'z') || (b >= '0' && b <= '9') || b == '_'
}

func overlapsAny(start, end int, spans []textSpan) bool {
	for _, sp := range spans {
		if start < sp.end && end > sp.start {
			return true
		}
	}
	return false
}
