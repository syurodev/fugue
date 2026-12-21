package hostapi

import (
	"github.com/syurodev/fugue/internal/app"
	transcriptv1 "github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1"
)

// protoTextAnnotations maps the host's reading of a message's text (GPUI G.8, FUG-395); nil stays unset.
func protoTextAnnotations(in *app.TranscriptTextAnnotations) *transcriptv1.TranscriptTextAnnotations {
	if in == nil {
		return nil
	}
	out := &transcriptv1.TranscriptTextAnnotations{Truncated: in.Truncated}
	for i := range in.Links {
		link := &in.Links[i]
		out.Links = append(out.Links, &transcriptv1.TranscriptLinkAnnotation{
			Url: link.URL, Kind: link.Kind, Openable: link.Openable, PublicHttps: link.PublicHTTPS,
			BadgeKind: link.BadgeKind, BadgeLabel: link.BadgeLabel,
		})
	}
	for i := range in.Images {
		image := &in.Images[i]
		out.Images = append(out.Images, &transcriptv1.TranscriptImageAnnotation{
			Src: image.Src, Kind: image.Kind, Allowed: image.Allowed, LocalPath: image.LocalPath,
			FallbackLabel: image.FallbackLabel, FallbackTooltip: image.FallbackTooltip,
			LoadLabel: image.LoadLabel, LoadTooltip: image.LoadTooltip,
		})
	}
	for i := range in.FileRefs {
		ref := &in.FileRefs[i]
		out.FileRefs = append(out.FileRefs, &transcriptv1.TranscriptFileRefAnnotation{
			Kind: ref.Kind, Start: safeUint32(ref.Start), End: safeUint32(ref.End), Text: ref.Text, Path: ref.Path,
			Line: nonNegative(ref.Line), LineEnd: nonNegative(ref.LineEnd), Folder: ref.Folder,
		})
	}
	return out
}

// nonNegative is a line number as the wire reads it; the annotator never makes a negative one.
func nonNegative(n int64) uint64 {
	if n < 0 {
		return 0
	}
	return uint64(n)
}
