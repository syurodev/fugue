package app

import (
	"context"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/vendor"
)

// VendorCheckLimit bounds one vendor's check: a CLI that stalls ends as a
// failed check instead of holding the others (FUG-127).
const VendorCheckLimit = 10 * time.Second

// Outcomes of one vendor check. Only CheckOK carries a probe.
const (
	CheckOK           = string(vendor.CheckOutcomeOK)
	CheckNotInstalled = string(vendor.CheckOutcomeNotInstalled)
	CheckFailed       = string(vendor.CheckOutcomeFailed)
	CheckTimedOut     = string(vendor.CheckOutcomeTimedOut)
)

// vendorCheck is the result of checking one vendor.
type vendorCheck struct {
	Vendor  string
	Outcome string
	Probe   vendor.Probe
}

// checkFlight is one vendor check in flight that concurrent callers share, so
// two windows, or an auto-check on open plus Refresh, run each CLI once.
type checkFlight struct {
	done    chan struct{}
	res     vendorCheck
	waiters int
}

// checkVendors checks every named vendor in parallel and returns a result per
// vendor in order, so one missing or stalled CLI never fails the others. Each
// result is also recorded on the vendor's account. A vendor already being
// checked is not checked again: the call waits for that check's result.
func (s *VendorService) checkVendors(ctx context.Context, names []string) []vendorCheck {
	out := make([]vendorCheck, len(names))
	tasks := make([]*supervise.Task, len(names))
	for i, name := range names {
		out[i] = vendorCheck{Vendor: name, Outcome: CheckFailed}
		tasks[i] = supervise.Go(ctx, "vendor-check-wait:"+name, func(taskCtx context.Context) error {
			out[i] = s.checkVendorShared(taskCtx, name)
			return nil
		})
	}
	for _, task := range tasks {
		<-task.Done()
	}
	return out
}

// checkVendorShared joins the vendor's check in flight, or starts one. The
// check runs on its own task, not on the first caller's context, so a caller
// that gives up never cancels the others; each caller waits only as long as its
// own context allows and gets a failed result, recorded nowhere, if that ends
// first.
func (s *VendorService) checkVendorShared(ctx context.Context, name string) vendorCheck {
	s.flightMu.Lock()
	flight, running := s.flights[name]
	if running {
		flight.waiters++
	} else {
		flight = &checkFlight{done: make(chan struct{})}
		if s.flights == nil {
			s.flights = make(map[string]*checkFlight)
		}
		s.flights[name] = flight
	}
	s.flightMu.Unlock()
	if !running {
		supervise.Go(context.WithoutCancel(ctx), "vendor-check:"+name, func(taskCtx context.Context) error {
			flight.res = vendorCheck{Vendor: name, Outcome: CheckFailed}
			defer func() {
				s.flightMu.Lock()
				delete(s.flights, name)
				s.flightMu.Unlock()
				close(flight.done)
			}()
			flight.res = s.checkVendor(taskCtx, name)
			return nil
		})
	}
	select {
	case <-flight.done:
		return flight.res
	case <-ctx.Done():
		return vendorCheck{Vendor: name, Outcome: CheckFailed}
	}
}

// checkVendor probes one vendor's default account under VendorCheckLimit and
// records the result: a login for a completed probe, a missing CLI, or a
// failed check that keeps the last known state.
func (s *VendorService) checkVendor(ctx context.Context, name string) vendorCheck {
	res := vendorCheck{Vendor: name, Outcome: CheckFailed}
	ad, err := s.adapterFor(name)
	if err != nil {
		return res
	}
	ctx, cancel := context.WithTimeout(ctx, VendorCheckLimit)
	defer cancel()
	probe, err := ad.Probe(ctx, vendor.AccountHome{})
	switch code := errcode.CodeOf(err); {
	case err == nil:
		s.observeLogin(name, probe.Login)
		s.logProbeResult(ctx, name, &probe)
		res.Outcome, res.Probe = CheckOK, probe
		s.probes.put(name, &res)
		s.startQuotaRead(name, ad, probe.Login)
	case code == errcode.NotFound:
		if s.accounts != nil {
			s.accounts.ObserveCLIMissing(name)
		}
		res.Outcome = CheckNotInstalled
		s.probes.put(name, &res)
	default:
		if code == errcode.DeadlineExceeded {
			res.Outcome = CheckTimedOut
		}
		s.probes.put(name, &res)
		if s.accounts != nil {
			s.accounts.ObserveCheckFailed(name, vendor.CheckOutcome(res.Outcome))
		}
		s.log().WarnContext(ctx, "vendor check failed", "vendor", name, "code", code)
	}
	return res
}

// startQuotaRead starts the quota read of a vendor whose CLI states it by a
// command of its own (vendor.QuotaReader), off the check's critical path: the
// command takes seconds, and a check backs the pane, Refresh and the draft
// chat probe. It starts only right after this check saw the login signed in,
// because that command starts a sign-in flow when the CLI is signed out. The
// read is a task of the host's lifetime (host close stops its process tree and
// joins it) bounded by VendorCheckLimit, at most one per vendor: a check that
// finds one running starts no second. Whatever the read finds, the check's own
// outcome stands, and a known quota reaches the pane through the account's
// change event on the quota topic.
func (s *VendorService) startQuotaRead(name string, ad vendor.Adapter, login vendor.LoginState) {
	reader, ok := ad.(vendor.QuotaReader)
	if !ok || login != vendor.LoginActive || s.accounts == nil || s.goTask == nil {
		return
	}
	s.flightMu.Lock()
	if s.quotaReads[name] {
		s.flightMu.Unlock()
		return
	}
	if s.quotaReads == nil {
		s.quotaReads = make(map[string]bool)
	}
	s.quotaReads[name] = true
	s.flightMu.Unlock()
	s.goTask("vendor-quota:"+name, func(taskCtx context.Context) error {
		defer func() {
			s.flightMu.Lock()
			delete(s.quotaReads, name)
			s.flightMu.Unlock()
		}()
		readCtx, cancel := context.WithTimeout(taskCtx, VendorCheckLimit)
		defer cancel()
		s.readQuota(readCtx, name, reader)
		return nil
	})
}

// readQuota runs one quota command and records a known reading on the
// vendor's default account. An unknown reading or a failed read keeps what the
// account knew.
func (s *VendorService) readQuota(ctx context.Context, name string, reader vendor.QuotaReader) {
	reading, err := reader.ReadQuota(ctx, vendor.AccountHome{})
	if err != nil {
		s.log().InfoContext(ctx, "vendor quota read failed", "vendor", name, "code", errcode.CodeOf(err))
		return
	}
	if reading.Known {
		s.accounts.ObserveQuota(name, &reading.Limit)
	}
	s.log().InfoContext(ctx, "vendor quota read", "vendor", name, "known", reading.Known, "windows", len(reading.Limit.Windows))
}
