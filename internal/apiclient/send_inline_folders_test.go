package apiclient

import (
	"net/http"
	"testing"
)

// An editor sends its unsaved draft together with the file's path: the folders above the file must still apply (FUG-352).
func TestInlineSendKeepsFolderChain(t *testing.T) {
	t.Parallel()
	files := newMemFiles()
	files.data[APIRootDir+"/"+CollectionFileName] = "schema: 1\nname: Root\nauth:\n  type: bearer\n  token: \"{{folder_token}}\"\nvariables:\n  - name: folder_token\n    value: plain\n  - name: base_url\n    value: https://folder.example.internal\n"
	svc, err := New(&Options{Files: files})
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	draft := Request{
		Schema: 1, Name: "draft", Protocol: ProtocolHTTP,
		Target: HTTPTarget{Method: http.MethodGet, URL: "{{base_url}}/users"},
	}

	withPath, err := svc.prepareSendPlan(t.Context(), &SendInput{WorkspaceID: "ws1", Path: APIRootDir + "/users/get.request.yaml", InlineRequest: &draft})
	if err != nil {
		t.Fatalf("prepareSendPlan with path: %v", err)
	}
	if len(withPath.folders) != 1 {
		t.Fatalf("folders = %d, want the root folder", len(withPath.folders))
	}
	if got, want := withPath.display.URL, "https://folder.example.internal/users"; got != want {
		t.Fatalf("display URL = %q, want %q (folder variable)", got, want)
	}

	if withPath.display.Auth == nil || withPath.display.Auth.Type != AuthBearer {
		t.Fatalf("display auth = %+v, want the folder's bearer", withPath.display.Auth)
	}

	// Without a path there is no folder to look under: the draft stands alone and an undefined variable is refused.
	if _, err = svc.prepareSendPlan(t.Context(), &SendInput{WorkspaceID: "ws1", InlineRequest: &draft}); err == nil {
		t.Fatal("inline send without a path resolved a folder variable")
	}
}
