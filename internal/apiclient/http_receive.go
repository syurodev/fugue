package apiclient

import (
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
	total, truncated, saved, err := c.streamResponseBody(ctx, resp, emit)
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
		SavedToFile:    saved,
		SavedPath:      c.in.SaveBodyPath,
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
			StatusText: resp.Status,
			Headers:    masked,
		},
	})
}

func (c *httpConn) streamResponseBody(ctx context.Context, resp *http.Response, emit func(ExchangeEvent) error) (int64, bool, bool, error) {
	dec, err := openResponseDecoder(resp.Body, resp.Header.Get("Content-Encoding"), c.maxResp)
	if err != nil {
		return 0, false, false, err
	}
	defer closeQuietly(dec)

	var (
		saveTgt *saveTarget
		tmpName string
		saveF   io.WriteCloser
	)
	if c.in.SaveBodyPath != "" {
		saveTgt, err = resolveSaveTarget(c.in.SaveBodyPath)
		if err != nil {
			return 0, false, false, err
		}
		defer saveTgt.close()
		f, name, ferr := saveTgt.createTemp(c.in.ExchangeID)
		if ferr != nil {
			return 0, false, false, ferr
		}
		saveF = f
		tmpName = name
		defer saveTgt.removeTemp(tmpName)
	}
	total, truncated, err := c.copyResponseChunks(ctx, dec, saveF, emit)
	if saveF != nil {
		if cerr := saveF.Close(); cerr != nil && err == nil {
			err = badSavePath("could not close saved response file")
		}
	}
	if err != nil {
		return total, truncated, false, err
	}
	if saveTgt != nil {
		if cerr := saveTgt.commitTemp(tmpName); cerr != nil {
			return total, truncated, false, cerr
		}
		return total, truncated, true, nil
	}
	return total, truncated, false, nil
}

func (c *httpConn) copyResponseChunks(ctx context.Context, dec io.Reader, saveF io.Writer, emit func(ExchangeEvent) error) (int64, bool, error) {
	buf := make([]byte, responseChunkBytes)
	var total, previewSent int64
	truncated := false
	for {
		if err := ctx.Err(); err != nil {
			return total, truncated, c.classifyTransportErr(ctx, err)
		}
		n, rerr := dec.Read(buf)
		if n > 0 {
			var procErr error
			total, previewSent, truncated, procErr = c.handleResponseChunk(buf[:n], saveF, total, previewSent, truncated, emit)
			if procErr != nil {
				return total, truncated, procErr
			}
		}
		done, stopErr := c.handleChunkReadErr(ctx, rerr)
		if stopErr != nil {
			return total, truncated, stopErr
		}
		if done || (saveF == nil && truncated) {
			return total, truncated, nil
		}
	}
}

func (c *httpConn) handleResponseChunk(chunk []byte, saveF io.Writer, total, previewSent int64, truncated bool, emit func(ExchangeEvent) error) (int64, int64, bool, error) {
	total += int64(len(chunk))
	if saveF != nil {
		if _, werr := saveF.Write(chunk); werr != nil {
			return total, previewSent, truncated, badSavePath("could not write saved response file")
		}
	}
	previewSent, truncated, emitErr := c.emitPreviewChunk(chunk, previewSent, truncated, emit, nil)
	return total, previewSent, truncated, emitErr
}

func (c *httpConn) handleChunkReadErr(ctx context.Context, rerr error) (bool, error) {
	if rerr == nil {
		return false, nil
	}
	if errors.Is(rerr, io.EOF) {
		return true, nil
	}
	if errcode.CodeOf(rerr) == errcode.APIClientDecompressionBomb {
		return false, rerr
	}
	return false, c.classifyTransportErr(ctx, rerr)
}

func (c *httpConn) emitPreviewChunk(chunk []byte, previewSent int64, truncated bool, emit func(ExchangeEvent) error, readErr error) (int64, bool, error) {
	if previewSent >= c.previewCap {
		return previewSent, true, readErr
	}
	remain := c.previewCap - previewSent
	toEmit := chunk
	if int64(len(toEmit)) > remain {
		toEmit = toEmit[:remain]
		truncated = true
	}
	redacted := []byte(c.in.Redactor.Redact(string(toEmit)))
	if err := emit(ExchangeEvent{
		ExchangeID: c.in.ExchangeID,
		Kind:       EventReceived,
		Timestamp:  c.transport.clk.Now().UTC(),
		Received: &ReceivedEvent{
			Chunk:     redacted,
			Truncated: truncated,
		},
	}); err != nil {
		return previewSent, truncated, err
	}
	return previewSent + int64(len(toEmit)), truncated, readErr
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
