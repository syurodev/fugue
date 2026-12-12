package sshconn

import (
	"context"

	"golang.org/x/crypto/ssh"
)

func (h *hub) onKeepaliveTick(ctx context.Context, st *hubState) {
	st.kaC, st.kaStop = nil, nil
	if st.chain == nil {
		return
	}
	if st.outstand {
		st.misses++
		if st.misses >= KeepaliveMisses {
			h.m.s.log.WarnContext(ctx, "ssh keepalive missed; closing the client")
			h.onDead(ctx, st)
			return
		}
	} else {
		st.outstand = true
		h.sendKeepalive(st.gen, st.chain.client)
	}
	h.armKeepalive(st)
}

func (h *hub) sendKeepalive(gen uint64, client *ssh.Client) {
	h.wg.Add(1)
	h.m.s.goTask("sshconn.keepalive", func(context.Context) error {
		defer h.wg.Done()
		_, _, err := client.SendRequest(keepaliveRequest, true, nil)
		select {
		case h.kaCh <- kaResult{gen: gen, err: err}:
		case <-h.done:
		}
		return nil
	})
}

func (h *hub) onKeepaliveResult(ctx context.Context, st *hubState, r kaResult) {
	if r.gen != st.gen || st.chain == nil {
		return
	}
	if r.err != nil {
		h.onDead(ctx, st)
		return
	}
	st.outstand, st.misses = false, 0
	// The client lived through an interval: a later drop gets its reconnect.
	st.reconnected = false
}

func (h *hub) armKeepalive(st *hubState) {
	h.stopKeepalive(st)
	t := h.m.s.clk.NewTimer(KeepaliveInterval)
	st.kaC, st.kaStop = t.C(), t.Stop
}

func (h *hub) stopKeepalive(st *hubState) {
	if st.kaStop != nil {
		st.kaStop()
	}
	st.kaC, st.kaStop = nil, nil
}
