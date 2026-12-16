package apiclient

import (
	"context"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

type issueTreeFiles struct {
	*memFiles
	issues []TreeIssue
}

func (f *issueTreeFiles) ListAPITree(ctx context.Context, wsID, root string, maxEntries int) (TreeListing, error) {
	listing, err := f.memFiles.ListAPITree(ctx, wsID, root, maxEntries)
	if err != nil {
		return TreeListing{}, err
	}
	listing.Issues = append(listing.Issues, f.issues...)
	return listing, nil
}

type racingActiveEnv struct {
	*memActiveEnv
	swapOnGet string
	swapped   bool
}

func (r *racingActiveEnv) GetActiveEnvironment(ctx context.Context, wsID string) (string, error) {
	val, err := r.memActiveEnv.GetActiveEnvironment(ctx, wsID)
	if err == nil && !r.swapped && r.swapOnGet != "" {
		r.swapped = true
		r.values[wsID] = r.swapOnGet
	}
	return val, err
}

func TestAPINegativeSchemaRejected(t *testing.T) {
	t.Parallel()
	folder := Folder{Schema: -1, Name: "bad"}
	if err := ValidateFolder(&folder); errcode.CodeOf(err) != errcode.APIClientInvalid {
		t.Fatalf("ValidateFolder(-1): got %v (%v), want api_client.invalid", errcode.CodeOf(err), err)
	}
	env := Environment{Schema: -1, Name: "bad", EnvLabel: "dev"}
	if err := ValidateEnvironment(&env); errcode.CodeOf(err) != errcode.APIClientInvalid {
		t.Fatalf("ValidateEnvironment(-1): got %v (%v), want api_client.invalid", errcode.CodeOf(err), err)
	}
	files := newMemFiles()
	svc, err := New(&Options{Files: files})
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	if _, err = svc.SaveEnvironment(t.Context(), "ws1", "", "bad", "", &env); errcode.CodeOf(err) != errcode.APIClientInvalid {
		t.Fatalf("SaveEnvironment(-1): got %v (%v), want api_client.invalid", errcode.CodeOf(err), err)
	}
	if len(files.data) != 0 {
		t.Fatalf("expected nothing written on negative schema, got %d files", len(files.data))
	}
}

func TestAPIEnvironmentsDirIssueShownOnce(t *testing.T) {
	t.Parallel()
	files := &issueTreeFiles{
		memFiles: newMemFiles(),
		issues:   []TreeIssue{{Path: EnvironmentsDir, Reason: "symlinks are not allowed"}},
	}
	svc, err := New(&Options{Files: files})
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	envs, err := svc.ListEnvironments(t.Context(), "ws1", "")
	if err != nil {
		t.Fatalf("ListEnvironments: %v", err)
	}
	if len(envs.BrokenFiles) != 1 || envs.BrokenFiles[0].Path != EnvironmentsDir {
		t.Fatalf("expected environments dir issue in ListEnvironments, got %+v", envs.BrokenFiles)
	}
	cols, err := svc.ListCollections(t.Context(), "ws1", "")
	if err != nil {
		t.Fatalf("ListCollections: %v", err)
	}
	if len(cols.BrokenFiles) != 0 {
		t.Fatalf("expected environments dir issue excluded from ListCollections, got %+v", cols.BrokenFiles)
	}
}

func TestAPISaveRequestOverMaxFileBytesWritesNothing(t *testing.T) {
	t.Parallel()
	files := newMemFiles()
	svc, err := New(&Options{Files: files})
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	oversized := strings.Repeat("m", MaxFileBytes+1)
	req := sampleRequest()
	req.Target = HTTPTarget{Method: testMethodPOST, URL: testVarBaseURL + "/huge", Body: &Body{Kind: BodyText, Text: oversized}}
	_, err = svc.SaveRequest(t.Context(), "ws1", "", &SaveRequestInput{
		Path: ".fugue/api/huge.request.yaml", Request: req,
	})
	if errcode.CodeOf(err) != errcode.APIClientLimitExceeded {
		t.Fatalf("expected limit_exceeded, got %v (%v)", errcode.CodeOf(err), err)
	}
	if strings.Contains(err.Error(), "mmmm") {
		t.Fatalf("error must not echo body content")
	}
	if len(files.data) != 0 {
		t.Fatalf("expected nothing written on oversized body, got %d files", len(files.data))
	}
}

func TestAPIDeleteEnvironmentCompareAndClear(t *testing.T) {
	t.Parallel()
	files := newMemFiles()
	baseActive := newMemActiveEnv()
	baseActive.values["ws1"] = "staging"
	racing := &racingActiveEnv{memActiveEnv: baseActive, swapOnGet: "prod"}
	svc, err := New(&Options{Files: files, ActiveEnv: racing})
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	rec, err := svc.SaveEnvironment(t.Context(), "ws1", "", "staging", "", &Environment{
		Schema: 1, Name: "StagingEnv", EnvLabel: "stage",
	})
	if err != nil {
		t.Fatalf("SaveEnvironment: %v", err)
	}
	if err = svc.DeleteEnvironment(t.Context(), "ws1", "", "staging", rec.Stamp.Version); err != nil {
		t.Fatalf("DeleteEnvironment: %v", err)
	}
	if got := baseActive.values["ws1"]; got != "prod" {
		t.Fatalf("expected concurrent selection 'prod' to survive compare-and-clear, got %q", got)
	}
}
