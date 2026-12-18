package app

import (
	"context"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

// Probe reports each requested vendor; an empty list means Claude. A vendor
// probed successfully in the last VendorProbeTTL answers from the cache.
func (s *VendorService) Probe(ctx context.Context, principal string, vendors []string) ([]VendorProbeView, error) {
	return s.probe(ctx, principal, vendors, false)
}

// ProbeFresh is Probe that runs every probe again: a user asked to refresh.
func (s *VendorService) ProbeFresh(ctx context.Context, principal string, vendors []string) ([]VendorProbeView, error) {
	return s.probe(ctx, principal, vendors, true)
}

func (s *VendorService) probe(ctx context.Context, principal string, vendors []string, fresh bool) ([]VendorProbeView, error) {
	if err := authorizeVendor(principal); err != nil {
		return nil, err
	}
	if len(vendors) == 0 {
		vendors = []string{VendorClaude}
	}
	for _, name := range vendors {
		if _, err := s.adapterFor(name); err != nil {
			return nil, err
		}
	}
	checks := make([]vendorCheck, len(vendors))
	var missing []string
	var missingAt []int
	for i, name := range vendors {
		if cached, ok := s.probes.get(name); ok && !fresh {
			checks[i] = cached
			continue
		}
		missing = append(missing, name)
		missingAt = append(missingAt, i)
	}
	ran := s.checkVendors(ctx, missing)
	for j := range ran {
		checks[missingAt[j]] = ran[j]
	}
	out := make([]VendorProbeView, 0, len(checks))
	for i := range checks {
		c := &checks[i]
		view := VendorProbeView{Vendor: c.Vendor, Outcome: c.Outcome}
		if c.Outcome == CheckOK {
			view.Version = c.Probe.Version
			view.Login, view.Capability = string(c.Probe.Login), c.Probe.Capability
		}
		out = append(out, view)
	}
	return out, nil
}

// userInput checks what a client sent and builds the vendor input: the text
// with the text attachments inlined under sanitised names, and the native ones.
func userInput(cmd *VendorInput) (vendor.Input, error) {
	if attErr := vendor.CheckAttachments(cmd.Attachments); attErr != nil {
		return vendor.Input{}, errcode.Wrap(errcode.CodeOf(attErr), "check attachments", attErr)
	}
	return vendor.Input{
		Text:        cmd.Text + vendor.InlineText(cmd.Attachments),
		Origin:      vendor.OriginUser,
		Attachments: vendor.NativeAttachments(cmd.Attachments),
	}, nil
}
