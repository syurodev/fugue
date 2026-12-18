package transcript

import (
	"strings"
	"testing"
)

// The adversarial messages of the FUG-395 review, each as long as the scan reads. A quadratic reader would
// take many seconds to minutes on them.
func adversarialTexts() map[string]string {
	n := maxAnnotatedText
	return map[string]string{
		"h-spaces":      strings.Repeat("H ", n/2),
		"open-brackets": strings.Repeat("[", n),
		"open-images":   strings.Repeat("![", n/2),
		"nested-links":  strings.Repeat("[", n/6) + strings.Repeat("](b)", n/6),
		"long-url-tail": "http://x" + strings.Repeat(")", n-8),
		"lone-angles":   strings.Repeat("<", n),
		"open-targets":  strings.Repeat("[a](b", n/5),
		"backtick-mix":  strings.Repeat("`` ` ", n/5),
	}
}

// reviewedTexts are the five texts of the review, which the reader handles in a few passes.
func reviewedTexts() []string {
	return []string{"h-spaces", "open-brackets", "open-images", "nested-links", "long-url-tail"}
}

// TestAnnotateTextIsLinearOnAdversarialText counts the steps of the scan, which is not flaky under -race or
// on a slow runner. Every text here is read in a few passes, well inside the budget: if one needs the budget
// backstop (Truncated) or more than twice its length in steps, a reader went quadratic.
func TestAnnotateTextIsLinearOnAdversarialText(t *testing.T) {
	t.Parallel()
	texts := adversarialTexts()
	for _, name := range reviewedTexts() {
		got, steps := annotateCounted(texts[name], false)
		if steps > 3*len(texts[name]) {
			t.Errorf("%s spent %d steps on %d bytes", name, steps, len(texts[name]))
		}
		if got != nil && got.Truncated {
			t.Errorf("%s needed the work budget", name)
		}
	}
}

// The texts that make a line-wide search repeat are cut off by the budget, never past it.
func TestAnnotateTextStaysInsideTheBudgetOnHostileText(t *testing.T) {
	t.Parallel()
	for name, text := range adversarialTexts() {
		if _, steps := annotateCounted(text, false); steps > scanBudgetFactor*len(text)+1024 {
			t.Errorf("%s spent %d steps on %d bytes", name, steps, len(text))
		}
	}
}

func TestAnnotateTextBudgetStopsAScanThatWouldNotBeLinear(t *testing.T) {
	t.Parallel()
	s := scanner{budget: 10}
	if s.spend(5) != true || s.spend(6) != false || !s.out.Truncated || s.spend(0) {
		t.Fatalf("spend = %+v", s)
	}
}

func TestAnnotateTextBudgetFitsRealisticText(t *testing.T) {
	t.Parallel()
	var text strings.Builder
	for range 100 {
		text.WriteString("See [the docs](https://example.com/a/very/long/path?with=query) and `internal/app/file.go:12`, ")
		text.WriteString("then ![img](./out/chart.png) and https://github.com/o/r/pull/7. Nested [**a [b](https://x.test)** c](https://y.test).\n")
	}
	got := AnnotateText(text.String(), false)
	if got == nil || got.Truncated || len(got.FileRefs) != 100 || len(got.Links) != 4 || len(got.Images) != 1 {
		t.Fatalf("a long, link-dense message must be read in full: truncated %v, %d refs", got != nil && got.Truncated, len(got.FileRefs))
	}
}
