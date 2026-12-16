package apiclient

import (
	"bytes"
	"context"
	"encoding/base64"
	"io"
	"mime/multipart"
	"net/textproto"
	"net/url"
	"path"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
)

// Transport and HTTP limits (api-client.mdx §14).
const (
	MaxRequestBodyBytes          int64 = 32 << 20  // 32 MiB
	MaxTotalHeaderBytes                = 64 * 1024 // 64 KiB
	MaxSingleHeaderBytes               = 8 * 1024  // 8 KiB
	MaxRedirects                       = 10
	DefaultPreviewCapBytes       int64 = 10 << 20  // 10 MiB
	DefaultMaxResponseBytes      int64 = 256 << 20 // 256 MiB
	MaxDecompressionRatio        int64 = 100
	DefaultRequestTimeoutSeconds       = 30
	MaxUserRequestTimeoutSeconds       = 600 // 10 min
	MaxConcurrentSendsPerWS            = 8
	responseChunkBytes                 = 64 * 1024
	schemeHTTPS                        = "https"
)

func hasCRLFOrNUL(s string) bool {
	return strings.ContainsAny(s, "\r\n\x00")
}

func isHostManagedHeader(name string) bool {
	switch strings.ToLower(strings.TrimSpace(name)) {
	case "host", "content-length", "transfer-encoding", "connection":
		return true
	default:
		return false
	}
}

// validateAndBuildURL validates the substituted URL (no CR/LF/NUL, http/https
// scheme, non-empty host) and appends enabled query parameters and api_key
// query auth. Errors never echo the substituted URL.
func validateAndBuildURL(sv *SendView) (string, error) {
	u, err := parseAndValidateBaseURL(sv.URL.Reveal())
	if err != nil {
		return "", err
	}
	if err := appendQueryParams(u, sv.Query, sv.Auth); err != nil {
		return "", err
	}
	return u.String(), nil
}

func parseAndValidateBaseURL(rawURL string) (*url.URL, error) {
	if hasCRLFOrNUL(rawURL) {
		return nil, errcode.New(errcode.APIClientInvalid, "URL contains forbidden control characters (CR, LF or NUL)")
	}
	u, err := url.Parse(rawURL)
	if err != nil {
		return nil, errcode.New(errcode.APIClientInvalid, "URL is not valid")
	}
	if u.Scheme != ProtocolHTTP && u.Scheme != schemeHTTPS {
		return nil, errcode.New(errcode.APIClientInvalid, "URL scheme must be http or https")
	}
	if u.Hostname() == "" {
		return nil, errcode.New(errcode.APIClientInvalid, "URL host is required")
	}
	return u, nil
}

func appendQueryParams(u *url.URL, query []SecretKeyValue, auth *SecretAuth) error {
	q := u.Query()
	for _, kv := range query {
		if !kv.Enabled {
			continue
		}
		if hasCRLFOrNUL(kv.Key) || hasCRLFOrNUL(kv.Value.Reveal()) {
			return errcode.New(errcode.APIClientInvalid, "query parameter contains forbidden control characters (CR, LF or NUL)")
		}
		q.Add(kv.Key, kv.Value.Reveal())
	}
	if auth != nil && auth.Type == AuthAPIKey && strings.EqualFold(auth.APIKeyIn, "query") {
		if hasCRLFOrNUL(auth.APIKeyName) || hasCRLFOrNUL(auth.APIKeyValue.Reveal()) {
			return errcode.New(errcode.APIClientInvalid, "API key query parameter contains forbidden control characters (CR, LF or NUL)")
		}
		q.Add(auth.APIKeyName, auth.APIKeyValue.Reveal())
	}
	u.RawQuery = q.Encode()
	return nil
}

// buildOutboundHeaders validates user headers (rejecting host-managed headers,
// CR/LF/NUL after substitution, and size caps) and applies auth headers.
func buildOutboundHeaders(sv *SendView) ([]SecretKeyValue, error) {
	if hasCRLFOrNUL(sv.Method) {
		return nil, errcode.New(errcode.APIClientInvalid, "method contains forbidden control characters (CR, LF or NUL)")
	}
	total := 0
	out := make([]SecretKeyValue, 0, len(sv.Headers)+1)
	for _, h := range sv.Headers {
		if !h.Enabled {
			continue
		}
		name := strings.TrimSpace(h.Key)
		val := h.Value.Reveal()
		if err := validateHeaderPair(name, val, &total); err != nil {
			return nil, err
		}
		out = append(out, SecretKeyValue{Key: name, Value: h.Value, Enabled: true})
	}
	authHeader, ok, err := buildAuthHeader(sv.Auth)
	if err != nil {
		return nil, err
	}
	if ok && !hasHeaderCaseInsensitive(out, authHeader.Key) {
		if err := validateHeaderPair(authHeader.Key, authHeader.Value.Reveal(), &total); err != nil {
			return nil, err
		}
		out = append(out, authHeader)
	}
	return out, nil
}

func validateHeaderPair(name, val string, total *int) error {
	if name == "" {
		return errcode.New(errcode.APIClientInvalid, "header name must not be empty")
	}
	if hasCRLFOrNUL(name) || hasCRLFOrNUL(val) {
		return errcode.New(errcode.APIClientInvalid, "header contains forbidden control characters (CR, LF or NUL)")
	}
	if isHostManagedHeader(name) {
		return errcode.New(errcode.APIClientInvalid, "header "+name+" is managed by the host and cannot be set")
	}
	pairLen := len(name) + len(val)
	if pairLen > MaxSingleHeaderBytes {
		return errcode.New(errcode.APIClientLimitExceeded, "header "+name+" exceeds maximum single header size")
	}
	*total += pairLen
	if *total > MaxTotalHeaderBytes {
		return errcode.New(errcode.APIClientLimitExceeded, "request headers exceed maximum total size")
	}
	return nil
}

func hasHeaderCaseInsensitive(list []SecretKeyValue, target string) bool {
	for _, h := range list {
		if strings.EqualFold(h.Key, target) {
			return true
		}
	}
	return false
}

func buildAuthHeader(a *SecretAuth) (SecretKeyValue, bool, error) {
	if a == nil {
		return SecretKeyValue{}, false, nil
	}
	switch a.Type {
	case AuthBearer:
		return SecretKeyValue{Key: "Authorization", Value: redact.NewSecret("Bearer " + a.Token.Reveal()), Enabled: true}, true, nil
	case AuthBasic:
		creds := a.Username + ":" + a.Password.Reveal()
		encoded := base64.StdEncoding.EncodeToString([]byte(creds))
		return SecretKeyValue{Key: "Authorization", Value: redact.NewSecret("Basic " + encoded), Enabled: true}, true, nil
	case AuthAPIKey:
		if strings.ToLower(a.APIKeyIn) == "query" {
			return SecretKeyValue{}, false, nil
		}
		if a.APIKeyName == "" {
			return SecretKeyValue{}, false, errcode.New(errcode.APIClientInvalid, "API key header name is required")
		}
		return SecretKeyValue{Key: a.APIKeyName, Value: a.APIKeyValue, Enabled: true}, true, nil
	default:
		return SecretKeyValue{}, false, nil
	}
}

// buildOutboundBody builds the request body reader, content type and size for
// all supported body kinds. File and multipart file parts are read through
// WorkspaceFilePort so symlinks leaving the workspace are refused.
func buildOutboundBody(ctx context.Context, workspaceID, rootName string, sv *SendView, wsFiles WorkspaceFilePort) (io.ReadCloser, string, int64, error) {
	switch sv.BodyKind {
	case "", BodyNone:
		return nil, "", 0, nil
	case BodyText:
		return bytesBody(sv.BodyText.Reveal(), "text/plain; charset=utf-8")
	case BodyJSON:
		return bytesBody(sv.BodyText.Reveal(), "application/json")
	case BodyXML:
		return bytesBody(sv.BodyText.Reveal(), "application/xml")
	case BodyFormURLEncoded:
		return buildFormBody(sv.BodyForm)
	case BodyMultipart:
		return buildMultipartBody(ctx, workspaceID, rootName, sv.BodyMultipart, wsFiles)
	case BodyFile:
		return buildFileBody(ctx, workspaceID, rootName, sv.BodyFilePath, wsFiles)
	default:
		return nil, "", 0, errcode.New(errcode.APIClientInvalid, "unsupported body kind: "+sv.BodyKind)
	}
}

func bytesBody(text, contentType string) (io.ReadCloser, string, int64, error) {
	n := int64(len(text))
	if n > MaxRequestBodyBytes {
		return nil, "", 0, errcode.New(errcode.APIClientLimitExceeded, "request body exceeds 32 MiB limit")
	}
	if n == 0 {
		return nil, contentType, 0, nil
	}
	return io.NopCloser(strings.NewReader(text)), contentType, n, nil
}

func buildFormBody(form []SecretKeyValue) (io.ReadCloser, string, int64, error) {
	vals := url.Values{}
	for _, kv := range form {
		if !kv.Enabled {
			continue
		}
		vals.Add(kv.Key, kv.Value.Reveal())
	}
	return bytesBody(vals.Encode(), "application/x-www-form-urlencoded")
}

func buildFileBody(ctx context.Context, workspaceID, rootName, relPath string, wsFiles WorkspaceFilePort) (io.ReadCloser, string, int64, error) {
	if relPath == "" {
		return nil, "", 0, errcode.New(errcode.APIClientInvalid, "file body path is required")
	}
	if wsFiles == nil {
		return nil, "", 0, errcode.New(errcode.Unavailable, "workspace file port is unavailable")
	}
	rc, size, err := wsFiles.OpenWorkspaceFile(ctx, workspaceID, rootName, relPath, MaxRequestBodyBytes)
	if err != nil {
		return nil, "", 0, mapFileErr("open body file", err)
	}
	return rc, "application/octet-stream", size, nil
}

func buildMultipartBody(ctx context.Context, workspaceID, rootName string, parts []SecretMultipartPart, wsFiles WorkspaceFilePort) (io.ReadCloser, string, int64, error) {
	var buf bytes.Buffer
	w := multipart.NewWriter(&buf)
	for _, p := range parts {
		if !p.Enabled {
			continue
		}
		if err := writeMultipartPart(ctx, w, workspaceID, rootName, p, wsFiles, &buf); err != nil {
			closeQuietly(w)
			return nil, "", 0, err
		}
	}
	if err := w.Close(); err != nil {
		return nil, "", 0, errcode.Wrap(errcode.Internal, "finalize multipart body", err)
	}
	if int64(buf.Len()) > MaxRequestBodyBytes {
		return nil, "", 0, errcode.New(errcode.APIClientLimitExceeded, "multipart request body exceeds 32 MiB limit")
	}
	return io.NopCloser(bytes.NewReader(buf.Bytes())), w.FormDataContentType(), int64(buf.Len()), nil
}

func writeMultipartPart(ctx context.Context, w *multipart.Writer, workspaceID, rootName string, p SecretMultipartPart, wsFiles WorkspaceFilePort, buf *bytes.Buffer) error {
	if p.FilePath != "" {
		return writeMultipartFilePart(ctx, w, workspaceID, rootName, p, wsFiles, buf)
	}
	pw, err := w.CreateFormField(p.Name)
	if err != nil {
		return errcode.Wrap(errcode.Internal, "create multipart field", err)
	}
	if _, err := io.WriteString(pw, p.Value.Reveal()); err != nil {
		return errcode.Wrap(errcode.Internal, "write multipart field", err)
	}
	if int64(buf.Len()) > MaxRequestBodyBytes {
		return errcode.New(errcode.APIClientLimitExceeded, "multipart request body exceeds 32 MiB limit")
	}
	return nil
}

func writeMultipartFilePart(ctx context.Context, w *multipart.Writer, workspaceID, rootName string, p SecretMultipartPart, wsFiles WorkspaceFilePort, buf *bytes.Buffer) error {
	if wsFiles == nil {
		return errcode.New(errcode.Unavailable, "workspace file port is unavailable")
	}
	rc, size, err := wsFiles.OpenWorkspaceFile(ctx, workspaceID, rootName, p.FilePath, MaxRequestBodyBytes)
	if err != nil {
		return mapFileErr("open multipart file", err)
	}
	defer closeQuietly(rc)
	if int64(buf.Len())+size > MaxRequestBodyBytes {
		return errcode.New(errcode.APIClientLimitExceeded, "multipart request body exceeds 32 MiB limit")
	}
	h := make(textproto.MIMEHeader)
	disp := `form-data; name="` + escapeQuote(p.Name) + `"; filename="` + escapeQuote(path.Base(p.FilePath)) + `"`
	h.Set("Content-Disposition", disp)
	ct := p.ContentType
	if ct == "" {
		ct = "application/octet-stream"
	}
	h.Set("Content-Type", ct)
	pw, err := w.CreatePart(h)
	if err != nil {
		return errcode.Wrap(errcode.Internal, "create multipart file part", err)
	}
	if _, err := io.Copy(pw, io.LimitReader(rc, MaxRequestBodyBytes+1)); err != nil {
		return errcode.Wrap(errcode.Internal, "copy multipart file part", err)
	}
	if int64(buf.Len()) > MaxRequestBodyBytes {
		return errcode.New(errcode.APIClientLimitExceeded, "multipart request body exceeds 32 MiB limit")
	}
	return nil
}

func escapeQuote(s string) string {
	return strings.NewReplacer("\\", "\\\\", `"`, `\"`).Replace(s)
}

func closeQuietly(c io.Closer) {
	if c == nil {
		return
	}
	if err := c.Close(); err != nil {
		return
	}
}
