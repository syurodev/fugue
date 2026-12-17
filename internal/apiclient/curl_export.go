package apiclient

import (
	"context"
	"net/http"
	"net/url"
	"path"
	"strconv"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// ExportCurlResult holds the formatted curl command and the names of any secret
// variables referenced as $NAME placeholders (never their values).
type ExportCurlResult struct {
	Command         string
	SecretVariables []string
}

// ExportCurl builds a curl command from a saved request (or inline request)
// with secret variables rendered as $NAME placeholders and never real values.
func (s *Service) ExportCurl(ctx context.Context, workspaceID, rootName, relPath string, inlineReq *Request, envName string) (ExportCurlResult, error) {
	req, folders, err := s.loadExportRequest(ctx, workspaceID, rootName, relPath, inlineReq)
	if err != nil {
		return ExportCurlResult{}, err
	}
	env, hasEnv, err := s.loadExportEnvironment(ctx, workspaceID, rootName, envName)
	if err != nil {
		return ExportCurlResult{}, err
	}
	var envPtr *Environment
	if hasEnv {
		envPtr = &env
	}
	view, err := s.resolver.ResolveDisplay(&req, folders, envPtr)
	if err != nil {
		return ExportCurlResult{}, err
	}
	var settings *HTTPSettings
	if ht, ok := httpTargetOf(&req); ok {
		settings = ht.Settings
	}
	return FormatCurl(&view, settings), nil
}

func (s *Service) loadExportRequest(ctx context.Context, workspaceID, rootName, relPath string, inlineReq *Request) (Request, []Folder, error) {
	if inlineReq != nil {
		req := *inlineReq
		if req.Protocol == "" {
			req.Protocol = ProtocolHTTP
		}
		if err := ValidateRequest(&req); err != nil {
			return Request{}, nil, err
		}
		return req, nil, nil
	}
	rec, err := s.GetRequest(ctx, workspaceID, rootName, relPath)
	if err != nil {
		return Request{}, nil, err
	}
	folders, err := s.loadFolderChain(ctx, workspaceID, rootName, path.Dir(relPath))
	if err != nil {
		return Request{}, nil, err
	}
	return rec.Request, folders, nil
}

func (s *Service) loadExportEnvironment(ctx context.Context, workspaceID, rootName, envName string) (Environment, bool, error) {
	fromActive := false
	if envName == "" && s.activeEnv != nil {
		active, err := s.activeEnv.GetActiveEnvironment(ctx, workspaceID)
		if err != nil {
			return Environment{}, false, errcode.Wrap(errcode.CodeOf(err), "get active environment", err)
		}
		envName = active
		fromActive = active != ""
	}
	if envName == "" {
		return Environment{}, false, nil
	}
	return s.loadPreviewEnvironment(ctx, workspaceID, rootName, envName, fromActive)
}

// FormatCurl renders a resolved DisplayView into a safe curl command string.
// Any remaining {{name}} secret variables become $NAME shell placeholders.
func FormatCurl(view *DisplayView, settings *HTTPSettings) ExportCurlResult {
	parts := []string{"curl"}
	method := strings.ToUpper(strings.TrimSpace(view.Method))
	if method == "" {
		method = http.MethodGet
	}
	if method != http.MethodGet || hasExportBody(view.Body) {
		parts = append(parts, "-X", quoteCurlArg(method))
	}
	parts = appendExportSettings(parts, settings)
	parts = appendExportAuth(parts, view.Auth)
	parts = appendExportHeaders(parts, view.Headers)
	parts = appendExportBody(parts, view.Body)
	parts = append(parts, quoteCurlArg(buildExportURL(view)))

	cmd := NewRedactor(nil).Redact(strings.Join(parts, " "))
	return ExportCurlResult{
		Command:         cmd,
		SecretVariables: append([]string(nil), view.SecretVariables...),
	}
}

func hasExportBody(b *Body) bool {
	return b != nil && b.Kind != "" && b.Kind != BodyNone
}

func appendExportSettings(parts []string, s *HTTPSettings) []string {
	if s == nil {
		return parts
	}
	if s.FollowRedirects != nil && *s.FollowRedirects {
		parts = append(parts, "-L")
	}
	if s.VerifyTLS != nil && !*s.VerifyTLS {
		parts = append(parts, "-k")
	}
	if s.TimeoutSeconds > 0 {
		parts = append(parts, "-m", strconv.Itoa(s.TimeoutSeconds))
	}
	return parts
}

func appendExportAuth(parts []string, auth *Auth) []string {
	if auth == nil {
		return parts
	}
	switch auth.Type {
	case AuthBasic:
		parts = append(parts, "-u", quoteCurlArg(auth.Username+":"+auth.Password))
	case AuthBearer:
		parts = append(parts, "-H", quoteCurlArg("Authorization: Bearer "+auth.Token))
	case AuthAPIKey:
		if !strings.EqualFold(auth.APIKeyIn, "query") && auth.APIKeyName != "" {
			parts = append(parts, "-H", quoteCurlArg(auth.APIKeyName+": "+auth.APIKeyValue))
		}
	}
	return parts
}

func appendExportHeaders(parts []string, headers []KeyValue) []string {
	for _, h := range headers {
		if !h.IsEnabled() || strings.TrimSpace(h.Key) == "" {
			continue
		}
		parts = append(parts, "-H", quoteCurlArg(h.Key+": "+h.Value))
	}
	return parts
}

func appendExportBody(parts []string, b *Body) []string {
	if !hasExportBody(b) {
		return parts
	}
	switch b.Kind {
	case BodyText, BodyJSON, BodyXML:
		if b.Text != "" {
			parts = append(parts, "--data-raw", quoteCurlArg(b.Text))
		}
	case BodyFormURLEncoded:
		parts = appendExportForm(parts, b.Form)
	case BodyMultipart:
		parts = appendExportMultipart(parts, b.Multipart)
	case BodyFile:
		if b.FilePath != "" {
			parts = append(parts, "--data-binary", quoteCurlArg("@"+b.FilePath))
		}
	}
	return parts
}

func appendExportForm(parts []string, form []KeyValue) []string {
	for _, f := range form {
		if f.IsEnabled() {
			parts = append(parts, "--data-urlencode", quoteCurlArg(f.Key+"="+f.Value))
		}
	}
	return parts
}

func appendExportMultipart(parts []string, mp []MultipartPart) []string {
	for _, p := range mp {
		if !p.IsEnabled() {
			continue
		}
		if p.FilePath != "" {
			parts = append(parts, "-F", quoteCurlArg(p.Name+"=@"+p.FilePath))
			continue
		}
		parts = append(parts, "-F", quoteCurlArg(p.Name+"="+p.Value))
	}
	return parts
}

func buildExportURL(view *DisplayView) string {
	var params []string
	for _, q := range view.Query {
		if q.IsEnabled() {
			params = append(params, escapeQueryKeepVars(q.Key)+"="+escapeQueryKeepVars(q.Value))
		}
	}
	if view.Auth != nil && view.Auth.Type == AuthAPIKey && strings.EqualFold(view.Auth.APIKeyIn, "query") && view.Auth.APIKeyName != "" {
		params = append(params, escapeQueryKeepVars(view.Auth.APIKeyName)+"="+escapeQueryKeepVars(view.Auth.APIKeyValue))
	}
	if len(params) == 0 {
		return view.URL
	}
	sep := "?"
	if strings.Contains(view.URL, "?") {
		sep = "&"
	}
	return view.URL + sep + strings.Join(params, "&")
}

func escapeQueryKeepVars(s string) string {
	matches := varRefAny.FindAllStringIndex(s, -1)
	if len(matches) == 0 {
		return url.QueryEscape(s)
	}
	var b strings.Builder
	cursor := 0
	for _, m := range matches {
		b.WriteString(url.QueryEscape(s[cursor:m[0]]))
		b.WriteString(s[m[0]:m[1]])
		cursor = m[1]
	}
	b.WriteString(url.QueryEscape(s[cursor:]))
	return b.String()
}

// quoteCurlArg replaces {{name}} placeholders with ${NAME} and quotes the
// resulting argument safely for POSIX shells.
func quoteCurlArg(raw string) string {
	matches := varRefAny.FindAllStringSubmatchIndex(raw, -1)
	if len(matches) == 0 {
		return "'" + strings.ReplaceAll(raw, "'", `'\''`) + "'"
	}
	var b strings.Builder
	b.WriteByte('"')
	cursor := 0
	for _, m := range matches {
		writeDoubleQuotedLiteral(&b, raw[cursor:m[0]])
		b.WriteString("${")
		b.WriteString(sanitizeShellVar(raw[m[2]:m[3]]))
		b.WriteByte('}')
		cursor = m[1]
	}
	writeDoubleQuotedLiteral(&b, raw[cursor:])
	b.WriteByte('"')
	return b.String()
}

func writeDoubleQuotedLiteral(b *strings.Builder, s string) {
	for i := range len(s) {
		if s[i] == '!' {
			b.WriteString(`"'!'"`)
			continue
		}
		switch s[i] {
		case '\\', '"', '$', '`':
			b.WriteByte('\\')
		}
		b.WriteByte(s[i])
	}
}

func isShellVarChar(r rune) bool {
	return (r >= 'A' && r <= 'Z') || (r >= 'a' && r <= 'z') || (r >= '0' && r <= '9') || r == '_'
}

func sanitizeShellVar(name string) string {
	var b strings.Builder
	for _, r := range name {
		if isShellVarChar(r) {
			b.WriteRune(r)
		} else {
			b.WriteByte('_')
		}
	}
	out := b.String()
	if out == "" {
		return "SECRET"
	}
	if out[0] >= '0' && out[0] <= '9' {
		return "V_" + out
	}
	return out
}
