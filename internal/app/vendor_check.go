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
	CheckOK           = "ok"
	CheckNotInstalled = "not_installed"
	CheckFailed       = "failed"
	CheckTimedOut     = "timed_out"
)

// vendorCheck is the result of checking one vendor.
type vendorCheck struct {
	Vendor  string
	Outcome string
	Probe   vendor.Probe
}

// checkVendors checks every named vendor in parallel and returns a result per
// vendor in order, so one missing or stalled CLI never fails the others. Each
// result is also recorded on the vendor's account.
func (s *VendorService) checkVendors(ctx context.Context, names []string) []vendorCheck {
	out := make([]vendorCheck, len(names))
	tasks := make([]*supervise.Task, len(names))
	for i, name := range names {
		out[i] = vendorCheck{Vendor: name, Outcome: CheckFailed}
		tasks[i] = supervise.Go(ctx, "vendor-check:"+name, func(taskCtx context.Context) error {
			out[i] = s.checkVendor(taskCtx, name)
			return nil
		})
	}
	for _, task := range tasks {
		<-task.Done()
	}
	return out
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
	case code == errcode.NotFound:
		if s.accounts != nil {
			s.accounts.ObserveCLIMissing(name)
		}
		res.Outcome = CheckNotInstalled
	default:
		if s.accounts != nil {
			s.accounts.ObserveCheckFailed(name)
		}
		if code == errcode.DeadlineExceeded {
			res.Outcome = CheckTimedOut
		}
		s.log().WarnContext(ctx, "vendor check failed", "vendor", name, "code", code)
	}
	return res
}
