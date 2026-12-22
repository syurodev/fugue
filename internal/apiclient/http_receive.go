package apiclient

import (
	"bytes"
	"context"
	"crypto/tls"
	"crypto/x509"
	"errors"
	"io"
	"net"
	"net/http"
	"net/url"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

func (c *httpConn) Receive(ctx context.Context, emit func(ExchangeEvent) error) (CloseSummary, error) {
	c.mu.Lock()
	resp := c.resp
	downgraded := c.downgraded
	hops := append([]RedirectHop(nil), c.hops...)
	bytesSent := c.bytesSent
	metaTarget := c.metaTarget
	lastMethod := c.lastMethod
	c.mu.Unlock()
	if resp == nil {
		return CloseSummary{}, errcode.New(errcode.Internal, "no HTTP response available")
	}
	if downgraded {
		if err := emit(ExchangeEvent{
			ExchangeID: c.in.ExchangeID,
			Kind:       EventWarning,
			Timestamp:  c.transport.clk.Now().UTC(),
			Warning: &WarningEvent{
				Code:    "https_downgrade",
				Message: "redirect downgraded from HTTPS to HTTP",
			},
		}); err != nil {
			return CloseSummary{}, err
		}
	}
	if err := c.emitResponseHead(resp, emit); err != nil {
		return CloseSummary{}, err
	}
	total, truncated, savedPath, err := c.streamResponseBody(ctx, lastMethod, resp, emit)
	// A cancel closes the sockets, which can look like a failed or a complete response.
	if cerr := ctx.Err(); cerr != nil {
		return CloseSummary{}, c.classifyTransportErr(ctx, cerr)
	}
	if err != nil {
		return CloseSummary{}, err
	}
	timings := c.Timings()
	timings.TotalMs = c.transport.clk.Now().Sub(c.startTime).Milliseconds()
	return CloseSummary{
		Timings:        timings,
		BytesSent:      bytesSent,
		BytesReceived:  total,
		BodyTruncated:  truncated,
		SavedToFile:    savedPath != "",
		SavedPath:      savedPath,
		RedirectChain:  hops,
		InsecureTLS:    c.insecureTLS,
		MetadataTarget: metaTarget,
	}, nil
}

func (c *httpConn) emitResponseHead(resp *http.Response, emit func(ExchangeEvent) error) error {
	rawHeaders := make([]KeyValue, 0, len(resp.Header))
	for k, vals := range resp.Header {
		for _, v := range vals {
			rawHeaders = append(rawHeaders, KeyValue{Key: k, Value: v})
		}
	}
	masked := c.in.Redactor.RedactHeaders(rawHeaders)
	return emit(ExchangeEvent{
		ExchangeID: c.in.ExchangeID,
		Kind:       EventReceived,
		Timestamp:  c.transport.clk.Now().UTC(),
		Received: &ReceivedEvent{
			IsHead:     true,
			StatusCode: resp.StatusCode,
			StatusText: c.in.Redactor.Redact(resp.Status),
			Headers:    masked,
		},
	})
}

func shouldSkipBodyDecode(method string, resp *http.Response) bool {
	if strings.EqualFold(method, http.MethodHead) {
		return true
	}
	switch resp.StatusCode {
	case http.StatusNoContent, http.StatusNotModified:
		return true
	}
	return resp.ContentLength == 0
}

func peekFirstResponseChunk(dec io.Reader) (io.Reader, bool, error) {
	firstBuf := make([]byte, responseChunkBytes)
	firstN, firstErr := dec.Read(firstBuf)
	if firstErr != nil && !errors.Is(firstErr, io.EOF) {
		code := errcode.CodeOf(firstErr)
		if code == "" {
			code = errcode.APIClientInvalid
		}
		return nil, false, errcode.Wrap(code, "read response body", firstErr)
	}
	if firstN == 0 {
		return nil, true, nil
	}
	src := io.Reader(bytes.NewReader(firstBuf[:firstN]))
	if !errors.Is(firstErr, io.EOF) {
		src = io.MultiReader(src, dec)
	}
	return src, false, nil
}

func closeAndCommitSaveFile(saveTgt *saveTarget, saveF io.WriteCloser, tmpName, savedPath string, overwrite bool, err error) (string, error) {
	if saveF != nil {
		if cerr := saveF.Close(); cerr != nil && err == nil {
			err = badSavePath("could not close saved response file")
		}
	}
	if err != nil || saveTgt == nil {
		return "", err
	}
	if cerr := saveTgt.commitTemp(tmpName, overwrite); cerr != nil {
		return "", cerr
	}
	return savedPath, nil
}

func (c *httpConn) streamResponseBody(ctx context.Context, method string, resp *http.Response, emit func(ExchangeEvent) error) (int64, bool, string, error) {
	if shouldSkipBodyDecode(method, resp) {
		return 0, false, "", nil
	}
	dec, err := openResponseDecoder(resp.Body, resp.Header.Get("Content-Encoding"), c.maxResp)
	if err != nil {
		return 0, false, "", err
	}
	defer closeQuietly(dec)

	src, empty, err := peekFirstResponseChunk(dec)
	if err != nil || empty {
		return 0, false, "", err
	}
	savedPath, saveTgt, saveF, tmpName, overwrite, err := c.openSaveFileIfRequested()
	if err != nil {
		return 0, false, "", err
	}
	if saveTgt != nil {
		defer saveTgt.close()
		defer saveTgt.removeTemp(tmpName)
	}
	total, truncated, err := c.copyResponseChunks(ctx, src, saveF, emit)
	finalPath, saveErr := closeAndCommitSaveFile(saveTgt, saveF, tmpName, savedPath, overwrite, err)
	return total, truncated, finalPath, saveErr
}

func (c *httpConn) openSaveFileIfRequested() (string, *saveTarget, io.WriteCloser, string, bool, error) {
	savePath := c.in.SaveBodyPath
	overwrite := c.in.SaveOverwrite
	if c.in.SpendSaveGrant != nil {
		p, ov, err := c.in.SpendSaveGrant()
		if err != nil {
			return "", nil, nil, "", false, err
		}
		savePath, overwrite = p, ov
	}
	if savePath == "" {
		return "", nil, nil, "", false, nil
	}
	saveTgt, err := resolveSaveTarget(savePath)
	if err != nil {
		return "", nil, nil, "", false, err
	}
	if saveTgt.exists && !overwrite {
		saveTgt.close()
		return "", nil, nil, "", false, badSavePath("the file already exists and overwrite was not confirmed")
	}
	f, name, ferr := saveTgt.createTemp(c.in.ExchangeID)
	if ferr != nil {
		saveTgt.close()
		return "", nil, nil, "", false, ferr
	}
	return savePath, saveTgt, f, name, overwrite, nil
}

type previewStreamState struct {
	total       int64
	previewSent int64
	truncated   bool
	carry       []byte
	overlap     int
}

func (c *httpConn) copyResponseChunks(ctx context.Context, dec io.Reader, saveF io.Writer, emit func(ExchangeEvent) error) (int64, bool, error) {
	buf := make([]byte, responseChunkBytes)
	st := &previewStreamState{overlap: max(c.in.Redactor.MaxSecretLen()-1, 0)}
	for {
		done, err := c.readNextChunk(ctx, dec, buf, saveF, st, emit)
		if err != nil {
			return st.total, st.truncated, err
		}
		if done {
			if flushErr := c.flushPreviewCarry(st, emit); flushErr != nil {
				return st.total, st.truncated, flushErr
			}
			return st.total, st.truncated, nil
		}
	}
}

func (c *httpConn) readNextChunk(ctx context.Context, dec io.Reader, buf []byte, saveF io.Writer, st *previewStreamState, emit func(ExchangeEvent) error) (bool, error) {
	if err := ctx.Err(); err != nil {
		return false, c.classifyTransportErr(ctx, err)
	}
	n, rerr := dec.Read(buf)
	if n > 0 {
		if procErr := c.handleResponseChunk(buf[:n], saveF, st, emit); procErr != nil {
			return false, procErr
		}
	}
	done, stopErr := c.handleChunkReadErr(ctx, rerr)
	if stopErr != nil {
		return false, stopErr
	}
	return done || (saveF == nil && st.truncated), nil
}

func (c *httpConn) handleResponseChunk(chunk []byte, saveF io.Writer, st *previewStreamState, emit func(ExchangeEvent) error) error {
	st.total += int64(len(chunk))
	if saveF != nil {
		if _, werr := saveF.Write(chunk); werr != nil {
			return badSavePath("could not write saved response file")
		}
	}
	if st.previewSent >= c.previewCap {
		st.truncated = true
		return nil
	}
	combined := make([]byte, 0, len(st.carry)+len(chunk))
	combined = append(combined, st.carry...)
	combined = append(combined, chunk...)
	if st.overlap > 0 {
		emitted, carry := c.in.Redactor.RedactPrefix(string(combined), st.overlap)
		st.carry = []byte(carry)
		return c.emitAlreadyRedacted([]byte(emitted), st, emit)
	}
	return c.emitPreviewBytes(combined, st, emit)
}

func (c *httpConn) flushPreviewCarry(st *previewStreamState, emit func(ExchangeEvent) error) error {
	if len(st.carry) == 0 {
		return nil
	}
	data := st.carry
	st.carry = nil
	if st.previewSent >= c.previewCap {
		st.truncated = true
		return nil
	}
	return c.emitPreviewBytes(data, st, emit)
}

func (c *httpConn) emitPreviewBytes(data []byte, st *previewStreamState, emit func(ExchangeEvent) error) error {
	if len(data) == 0 {
		return nil
	}
	return c.emitAlreadyRedacted([]byte(c.in.Redactor.Redact(string(data))), st, emit)
}

func (c *httpConn) emitAlreadyRedacted(redacted []byte, st *previewStreamState, emit func(ExchangeEvent) error) error {
	if len(redacted) == 0 {
		return nil
	}
	remain := c.previewCap - st.previewSent
	if int64(len(redacted)) > remain {
		redacted = redacted[:remain]
		st.truncated = true
	}
	if err := emit(ExchangeEvent{
		ExchangeID: c.in.ExchangeID,
		Kind:       EventReceived,
		Timestamp:  c.transport.clk.Now().UTC(),
		Received:   &ReceivedEvent{Chunk: redacted, Truncated: st.truncated},
	}); err != nil {
		return err
	}
	st.previewSent += int64(len(redacted))
	return nil
}

func (c *httpConn) handleChunkReadErr(ctx context.Context, rerr error) (bool, error) {
	if rerr == nil {
		return false, nil
	}
	if errors.Is(rerr, io.EOF) {
		// Fail here too, so that a canceled exchange never commits a saved file.
		if cerr := ctx.Err(); cerr != nil {
			return false, c.classifyTransportErr(ctx, cerr)
		}
		return true, nil
	}
	code := errcode.CodeOf(rerr)
	if code == errcode.APIClientDecompressionBomb || code == errcode.APIClientLimitExceeded {
		return false, rerr
	}
	return false, c.classifyTransportErr(ctx, rerr)
}

func (c *httpConn) classifyTransportErr(ctx context.Context, err error) error {
	if errors.Is(err, context.Canceled) || errors.Is(ctx.Err(), context.Canceled) {
		return errcode.New(errcode.APIClientCanceled, "exchange canceled")
	}
	if errors.Is(err, context.DeadlineExceeded) || errors.Is(ctx.Err(), context.DeadlineExceeded) {
		return errcode.New(errcode.APIClientTimeout, "request timed out")
	}
	var (
		dnsErr  *net.DNSError
		certErr x509.UnknownAuthorityError
		hostErr x509.HostnameError
		invCert x509.CertificateInvalidError
		recErr  tls.RecordHeaderError
	)
	switch {
	case errors.As(err, &dnsErr):
		return errcode.New(errcode.APIClientDNSFailed, "DNS lookup failed for target host")
	case errors.As(err, &certErr), errors.As(err, &hostErr), errors.As(err, &invCert), errors.As(err, &recErr):
		return errcode.New(errcode.APIClientTLSFailed, "TLS verification or handshake failed")
	}
	msg := c.in.Redactor.RedactError(err)
	if strings.Contains(strings.ToLower(msg), "tls") || strings.Contains(strings.ToLower(msg), "certificate") {
		return errcode.New(errcode.APIClientTLSFailed, "TLS verification or handshake failed")
	}
	return errcode.New(errcode.APIClientConnectFailed, "connection failed: "+msg)
}

func isRedirectStatus(code int) bool {
	switch code {
	case http.StatusMovedPermanently, http.StatusFound, http.StatusSeeOther, http.StatusTemporaryRedirect, http.StatusPermanentRedirect:
		return true
	default:
		return false
	}
}

func sameOrigin(a, b *url.URL) bool {
	ah, ap := hostAndPort(a)
	bh, bp := hostAndPort(b)
	return strings.EqualFold(a.Scheme, b.Scheme) && strings.EqualFold(ah, bh) && ap == bp
}

func isRedirectToGET(status int, method string) bool {
	return status == http.StatusSeeOther || ((status == http.StatusFound || status == http.StatusMovedPermanently) && method == http.MethodPost)
}

func (c *httpConn) finishSend(resp *http.Response, method string, headers http.Header, bytesSent int64) SentMeta {
	rawHeaders := make([]KeyValue, 0, len(headers))
	for k, vals := range headers {
		rawHeaders = append(rawHeaders, KeyValue{Key: k, Value: strings.Join(vals, ", ")})
	}
	masked := c.in.Redactor.RedactHeaders(rawHeaders)
	c.mu.Lock()
	c.resp = resp
	c.bytesSent = bytesSent
	c.protoUsed = resp.Proto
	c.lastMethod = method
	c.mu.Unlock()
	return SentMeta{
		Action:       method,
		Metadata:     masked,
		BytesSent:    bytesSent,
		ProtocolUsed: resp.Proto,
	}
}
