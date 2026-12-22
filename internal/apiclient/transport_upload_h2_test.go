package apiclient

import (
	"context"
	"crypto/tls"
	"encoding/binary"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
)

const (
	h2Window        = 1 << 16
	h2Preface       = "PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n"
	h2FrameHeaders  = 0x1
	h2FrameSettings = 0x4
	h2FlagAck       = 0x1
	h2FlagEndStream = 0x1
	h2FlagEndHeader = 0x4
	h2Status200     = 0x88 // HPACK static table entry ":status: 200"
)

// sendUnverified sends to a test TLS server, confirming the insecure-TLS warning first.
func sendUnverified(ctx context.Context, t *testing.T, svc *Service, url string, emit func(ExchangeEvent) error) error {
	t.Helper()
	in := uploadInput(url)
	target, ok := in.InlineRequest.Target.(*HTTPTarget)
	if !ok {
		t.Fatal("upload target is not HTTP")
	}
	verify := false
	target.Settings = &HTTPSettings{VerifyTLS: &verify}
	if err := svc.Send(ctx, in, func(ev ExchangeEvent) error {
		if ev.WarningRequired != nil {
			in.WarningConfirmationToken = ev.WarningRequired.ConfirmationToken
		}
		return nil
	}); err != nil {
		t.Fatalf("Send for warning: %v", err)
	}
	return svc.Send(ctx, in, emit)
}

func writeH2Frame(w io.Writer, kind, flags byte, stream uint32, payload []byte) error {
	frame := binary.BigEndian.AppendUint32(nil, uint32(len(payload))<<8|uint32(kind)) // #nosec G115 -- at most one byte of payload.
	frame = binary.BigEndian.AppendUint32(append(frame, flags), stream)
	_, err := w.Write(append(frame, payload...))
	if err != nil {
		return errcode.Wrap(errcode.Internal, "write h2 frame", err)
	}
	return nil
}

// serveEndStreamNoRead is a valid HTTP/2 peer that answers 200 with END_STREAM, never grants
// more upload window, sends no reset, and reads until the client drops the connection.
func serveEndStreamNoRead(conn net.Conn) {
	if _, err := io.ReadFull(conn, make([]byte, len(h2Preface))); err != nil {
		return
	}
	if err := writeH2Frame(conn, h2FrameSettings, 0, 0, nil); err != nil {
		return
	}
	head := make([]byte, 9)
	for {
		if _, err := io.ReadFull(conn, head); err != nil {
			return
		}
		sizeAndKind := binary.BigEndian.Uint32(head)
		if _, err := io.CopyN(io.Discard, conn, int64(sizeAndKind>>8)); err != nil {
			return
		}
		var err error
		switch kind := sizeAndKind & 0xff; {
		case kind == h2FrameSettings && head[4]&h2FlagAck == 0:
			err = writeH2Frame(conn, h2FrameSettings, h2FlagAck, 0, nil)
		case kind == h2FrameHeaders:
			stream := binary.BigEndian.Uint32(head[5:])
			err = writeH2Frame(conn, h2FrameHeaders, h2FlagEndStream|h2FlagEndHeader, stream, []byte{h2Status200})
		}
		if err != nil {
			return
		}
	}
}

func TestH2UploadBodyClosedWhenResponseEndsAndServerStopsReading(t *testing.T) {
	t.Parallel()
	certs := httptest.NewTLSServer(http.NotFoundHandler())
	cert := certs.TLS.Certificates[0]
	certs.Close()
	ln, err := tls.Listen("tcp", "127.0.0.1:0", &tls.Config{
		MinVersion: tls.VersionTLS12, Certificates: []tls.Certificate{cert}, NextProtos: []string{"h2"},
	})
	if err != nil {
		t.Fatalf("listen: %v", err)
	}
	dropped := make(chan struct{})
	server := supervise.Go(t.Context(), "test-h2-peer", func(ctx context.Context) error {
		conn, aerr := ln.Accept()
		if aerr != nil {
			return nil
		}
		defer closeQuietly(conn)
		stop := context.AfterFunc(ctx, func() { closeQuietly(conn) })
		defer stop()
		serveEndStreamNoRead(conn)
		close(dropped)
		return nil
	})
	t.Cleanup(func() {
		closeQuietly(ln)
		server.Stop()
		testutil.Await(t, server.Done())
	})

	files := newTrackedFiles(t, 1000)
	svc := newUploadService(t, files)
	var proto string
	if err := sendUnverified(t.Context(), t, svc, "https://"+ln.Addr().String()+"/", func(ev ExchangeEvent) error {
		if ev.Connected != nil {
			proto = ev.Connected.ProtocolUsed
		}
		return nil
	}); err != nil {
		t.Fatalf("Send: %v", err)
	}
	if !strings.HasPrefix(proto, "HTTP/2") {
		t.Fatalf("protocol = %q, want HTTP/2", proto)
	}
	files.assertClosedOnce(t, 1)
	testutil.Await(t, dropped)
}

func TestH2StalledUploadEndsOnCancelAndTimeout(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		name string
		stop func(*Service, *clock.Fake)
		want errcode.Code
	}{
		{"vault_lock", func(s *Service, _ *clock.Fake) { s.OnVaultLock() }, errcode.APIClientCanceled},
		{"timeout", func(_ *Service, c *clock.Fake) { c.Advance(time.Hour) }, errcode.APIClientTimeout},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			release := make(chan struct{})
			srv := httptest.NewUnstartedServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
				rc := http.NewResponseController(w)
				w.WriteHeader(http.StatusOK)
				if err := rc.Flush(); err != nil {
					return
				}
				<-release // the upload is never read and the response never ends
			}))
			srv.EnableHTTP2 = true
			srv.Config.HTTP2 = &http.HTTP2Config{MaxReceiveBufferPerStream: h2Window}
			srv.StartTLS()
			t.Cleanup(srv.Close)
			t.Cleanup(func() { close(release) })

			files := newTrackedFiles(t, 1000)
			clk := clock.NewFake(time.Date(2026, 12, 16, 0, 0, 0, 0, time.UTC))
			svc, _ := newTransportTestService(t, &Options{WorkspaceFiles: files, Clock: clk})
			seedEnv(t, svc, &Environment{Schema: 1, Name: testEnvDev, EnvLabel: testEnvDev})
			head := make(chan struct{})
			done := make(chan error, 1)
			task := supervise.Go(t.Context(), "test-h2-stalled-send", func(ctx context.Context) error {
				done <- sendUnverified(ctx, t, svc, srv.URL, func(ev ExchangeEvent) error {
					if ev.Received != nil && ev.Received.IsHead {
						close(head)
					}
					return nil
				})
				return nil
			})
			t.Cleanup(func() { testutil.Await(t, task.Done()) })
			testutil.Await(t, head)
			testutil.Spin(t, "upload window used up", func() bool { return files.opened()[0].read.Load() > h2Window })
			tc.stop(svc, clk)
			if err := testutil.Await(t, done); errcode.CodeOf(err) != tc.want {
				t.Fatalf("Send = %v, want %s", err, tc.want)
			}
			files.assertClosedOnce(t, 1)
		})
	}
}

func TestCancelAfterResponseHeadIsNotSuccess(t *testing.T) {
	t.Parallel()
	srv := httptest.NewServer(http.HandlerFunc(answerEmpty))
	t.Cleanup(srv.Close)
	svc := newUploadService(t, newTrackedFiles(t, 1000))
	err := svc.Send(t.Context(), uploadInput(srv.URL), func(ev ExchangeEvent) error {
		if ev.Received != nil && ev.Received.IsHead {
			svc.OnVaultLock()
		}
		return nil
	})
	if errcode.CodeOf(err) != errcode.APIClientCanceled {
		t.Fatalf("Send = %v, want canceled", err)
	}
}

// answerEmpty reads the upload and answers with an empty body.
func answerEmpty(w http.ResponseWriter, r *http.Request) {
	if _, err := io.Copy(io.Discard, r.Body); err != nil {
		return
	}
	w.WriteHeader(http.StatusOK)
}
