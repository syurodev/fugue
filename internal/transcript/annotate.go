package transcript

import (
	"cmp"
	"slices"
	"strings"

	"github.com/syurodev/fugue/internal/urlpolicy"
)

// Annotations of message text (GPUI G.8, FUG-395). The host reads the text of a user or assistant message
// once, with one policy, and says which links a click may open, which remote images may load, how a bare
// link reads as a badge and which code spans and @mentions name a file. A client never fetches an image the
// host did not mark allowed, and keeps its own scheme check at the click as a second line.
//
// The scan is a small inline reader, not a markdown parser: it finds the inline links, images, autolinks,
// bare http(s) URLs and code spans of an assistant message outside fenced code blocks; a user's message is
// plain text and only has its @mentions read. It is bounded: it reads at most maxAnnotatedText bytes, spends
// at most a few steps per byte, and keeps at most the per-kind caps, and Truncated says any limit was hit.
// A target that is not annotated is one a client treats as not openable and not allowed.

const (
	// maxAnnotatedText is how many bytes of one message the scan reads.
	maxAnnotatedText = 256 << 10
	// The caps on the annotations of one item.
	maxLinkAnnotations    = 64
	maxImageAnnotations   = 32
	maxFileRefAnnotations = 128
	// maxTargetLen is the longest link or image target annotated.
	maxTargetLen = 2048
)

// Kinds of a file reference.
const (
	// FileRefCode is an inline code span that names a file.
	FileRefCode = "code"
	// FileRefMention is an @path in a user's message.
	FileRefMention = "mention"
)

// LinkAnnotation is the verdict on one link target of the text. Targets are listed once, in order of
// first appearance, and a client looks its link up by the exact target string.
type LinkAnnotation struct {
	URL string
	// Kind is "web", "mail" or "blocked"; Openable and PublicHTTPS are urlpolicy.Link's.
	Kind                  string
	Openable, PublicHTTPS bool
	BadgeKind, BadgeLabel string
}

// ImageAnnotation is the verdict on one image source of the text, listed once, looked up by exact source.
type ImageAnnotation struct {
	Src string
	// Kind is "remote", "local" or "blocked"; Allowed is true only for a remote image on a public host.
	Kind      string
	Allowed   bool
	LocalPath string
	// FallbackLabel and FallbackTooltip are the host's wording for an image the client cannot draw.
	FallbackLabel, FallbackTooltip string
	// LoadLabel and LoadTooltip are the wording of the click that loads a remote image; empty unless it is
	// remote and allowed.
	LoadLabel, LoadTooltip string
}

// FileRefAnnotation is a file named in the text. Start and End are the byte range of the span (the
// backtick-free code or the "@mention") in the text.
type FileRefAnnotation struct {
	Kind       string
	Start, End int
	Text       string
	FileRef
}

// TextAnnotations is everything the host found in the text of one message item.
type TextAnnotations struct {
	Links     []LinkAnnotation
	Images    []ImageAnnotation
	FileRefs  []FileRefAnnotation
	Truncated bool
}

// IsEmpty is true when nothing was found and nothing was cut.
func (a *TextAnnotations) IsEmpty() bool {
	return a == nil || len(a.Links) == 0 && len(a.Images) == 0 && len(a.FileRefs) == 0 && !a.Truncated
}

// scanBudgetFactor is how many steps per byte of text one message may spend.
const scanBudgetFactor = 4

// AnnotateText reads the text of a message. A user's message is plain text with @path mentions and nothing
// else; an assistant's is markdown, read for links, images and file references in code spans. It returns nil
// when there is nothing to say.
func AnnotateText(text string, user bool) *TextAnnotations {
	annotations, _ := annotateCounted(text, user)
	return annotations
}

// annotateCounted is AnnotateText that also says how many steps the scan spent.
func annotateCounted(text string, user bool) (*TextAnnotations, int) {
	if text == "" {
		return nil, 0
	}
	s := scanner{seenLinks: map[string]bool{}, seenImages: map[string]bool{}}
	if len(text) > maxAnnotatedText {
		text, s.out.Truncated = text[:maxAnnotatedText], true
	}
	budget := scanBudgetFactor*len(text) + 1024
	s.budget = budget
	if user {
		found, more := FindMentions(text, maxFileRefAnnotations)
		for i := range found {
			s.addFileRef(FileRefMention, found[i].Start, found[i].End, text[found[i].Start:found[i].End], found[i].FileRef)
		}
		s.out.Truncated = s.out.Truncated || more
	} else {
		s.scanText(text)
	}
	slices.SortStableFunc(s.out.FileRefs, func(a, b FileRefAnnotation) int { return cmp.Compare(a.Start, b.Start) })
	if s.out.IsEmpty() {
		return nil, budget - s.budget
	}
	return &s.out, budget - s.budget
}

type scanner struct {
	out                   TextAnnotations
	seenLinks, seenImages map[string]bool
	// budget is the work left for this message, in steps; stopped is set when it ran out.
	budget  int
	stopped bool
	// The state of the line being read: its bracket pairs, and where its next ">" is.
	line         string
	match, stack []int
	gtAt         int
	noGT         bool
}

// spend pays n steps of work and says whether the scan may go on. A message gets a budget of a few passes
// over its text, so a text built to make the reader backtrack ends the scan early, marked Truncated.
func (s *scanner) spend(n int) bool {
	if s.stopped {
		return false
	}
	if s.budget -= max(n, 0); s.budget < 0 {
		s.stopped, s.out.Truncated, s.budget = true, true, 0
		return false
	}
	return true
}

func (s *scanner) addLink(target string) {
	target = strings.TrimSpace(target)
	if target == "" || s.seenLinks[target] {
		return
	}
	if len(target) > maxTargetLen || len(s.out.Links) >= maxLinkAnnotations {
		s.out.Truncated = true
		return
	}
	s.seenLinks[target] = true
	class := urlpolicy.ClassifyLink(target)
	link := LinkAnnotation{URL: target, Kind: string(class.Kind), Openable: class.Openable, PublicHTTPS: class.PublicHTTPS}
	if badge, ok := urlpolicy.ClassifyBadge(target); ok && class.Openable {
		link.BadgeKind, link.BadgeLabel = string(badge.Kind), badge.Label
	}
	s.out.Links = append(s.out.Links, link)
}

func (s *scanner) addImage(src, alt string) {
	src = strings.TrimSpace(src)
	if src == "" || s.seenImages[src] {
		return
	}
	if len(src) > maxTargetLen || len(s.out.Images) >= maxImageAnnotations {
		s.out.Truncated = true
		return
	}
	s.seenImages[src] = true
	class := urlpolicy.ClassifyImageSrc(src)
	path := class.LocalPath
	if path == "" {
		path = src
	}
	loadLabel, loadTooltip := imageLoadWording(&class, src)
	s.out.Images = append(s.out.Images, ImageAnnotation{
		Src: src, Kind: string(class.Kind), Allowed: class.Allowed, LocalPath: class.LocalPath,
		FallbackLabel: imageFallbackLabel(alt, string(class.Kind), path), FallbackTooltip: imageFallbackTooltip,
		LoadLabel: loadLabel, LoadTooltip: loadTooltip,
	})
}

func (s *scanner) addFileRef(kind string, start, end int, text string, ref FileRef) {
	if len(s.out.FileRefs) >= maxFileRefAnnotations {
		s.out.Truncated = true
		return
	}
	s.out.FileRefs = append(s.out.FileRefs, FileRefAnnotation{Kind: kind, Start: start, End: end, Text: text, FileRef: ref})
}

// scanText walks the lines of text, skipping fenced code blocks.
func (s *scanner) scanText(text string) {
	fence := ""
	for offset := 0; offset < len(text) && !s.stopped; {
		end := strings.IndexByte(text[offset:], '\n')
		if end < 0 {
			end = len(text) - offset
		}
		line := text[offset : offset+end]
		if marker := fenceMarker(line); marker != "" {
			switch {
			case fence == "":
				fence = marker
			case strings.HasPrefix(marker, fence[:1]) && len(marker) >= len(fence):
				fence = ""
			}
		} else if fence == "" {
			s.scanLine(line, offset)
		}
		offset += end + 1
	}
}

// fenceMarker is the run of three or more backticks or tildes that opens a line (up to three spaces in).
func fenceMarker(line string) string {
	trimmed := strings.TrimLeft(line, " ")
	if len(line)-len(trimmed) > 3 || len(trimmed) < 3 || (trimmed[0] != '`' && trimmed[0] != '~') {
		return ""
	}
	run := len(trimmed) - len(strings.TrimLeft(trimmed, trimmed[:1]))
	if run < 3 {
		return ""
	}
	return trimmed[:run]
}

// annotateMessage annotates the text of a user or assistant message; every other item has none.
func annotateMessage(item *RowItem, text string) *TextAnnotations {
	if item.Kind != UserMessage && item.Kind != AssistantMessage {
		return nil
	}
	return AnnotateText(text, item.Kind == UserMessage)
}
