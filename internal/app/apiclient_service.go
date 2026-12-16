package app

import (
	"context"
	"errors"

	"github.com/syurodev/fugue/internal/apiclient"
	"github.com/syurodev/fugue/internal/appstate"
	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/secretstore"
	"github.com/syurodev/fugue/internal/workspace"
)

type (
	// APICollectionListing is the collection listing returned by ListCollections.
	APICollectionListing = apiclient.CollectionListing
	// APIRequestRecord is one request file together with its stamp.
	APIRequestRecord = apiclient.RequestRecord
	// APIRequestSummary is a summary row of a request file.
	APIRequestSummary = apiclient.RequestSummary
	// APIFolderRecord is one collection.yaml record together with its stamp.
	APIFolderRecord = apiclient.FolderRecord
	// APIFolder is a parsed collection.yaml document.
	APIFolder = apiclient.Folder
	// APIRequest is a parsed *.request.yaml document.
	APIRequest = apiclient.Request
	// APIHTTPTarget holds HTTP-specific fields of a request.
	APIHTTPTarget = apiclient.HTTPTarget
	// APIKeyValue is a key/value entry for headers, query params or form fields.
	APIKeyValue = apiclient.KeyValue
	// APIBody describes a request body.
	APIBody = apiclient.Body
	// APIMultipartPart is one multipart form part.
	APIMultipartPart = apiclient.MultipartPart
	// APIGraphQLBody holds GraphQL query data.
	APIGraphQLBody = apiclient.GraphQLBody
	// APIHTTPSettings holds per-request HTTP settings.
	APIHTTPSettings = apiclient.HTTPSettings
	// APIAuth configures authentication for a request or folder.
	APIAuth = apiclient.Auth
	// APIExtractRule is a declarative extraction rule.
	APIExtractRule = apiclient.ExtractRule
	// APIAssertRule is a declarative assertion rule.
	APIAssertRule = apiclient.AssertRule
	// APIVariable is a non-secret variable on a request or folder.
	APIVariable = apiclient.Variable
	// APIEnvironment is a parsed environment YAML document.
	APIEnvironment = apiclient.Environment
	// APIEnvVariable is one variable inside an environment.
	APIEnvVariable = apiclient.EnvVariable
	// APIEnvironmentRecord is an environment file together with its stamp.
	APIEnvironmentRecord = apiclient.EnvironmentRecord
	// APIEnvironmentListing is the listing returned by ListEnvironments.
	APIEnvironmentListing = apiclient.EnvironmentListing
	// APIFileStamp identifies a file version on disk.
	APIFileStamp = apiclient.FileStamp
	// APIFileIssue describes a broken or unsupported file under .fugue/api/.
	APIFileIssue = apiclient.FileIssue
	// APIDuplicateID flags request files sharing the same UUID.
	APIDuplicateID = apiclient.DuplicateID
	// APIDisplayView is the resolved preview safe to return to the UI.
	APIDisplayView = apiclient.DisplayView
	// APISaveRequestInput is the input to SaveRequest.
	APISaveRequestInput = apiclient.SaveRequestInput
)

// moduleServices groups the database and API client service pointers embedded
// into HostRuntime.
type moduleServices struct {
	databaseService  *DatabaseService
	apiClientService *APIClientService
}

// APIClientService composes internal/apiclient behind the Host API with
// local-principal enforcement (api-client.mdx §11).
type APIClientService struct {
	svc *apiclient.Service
}

func initAPIClient(hp *HostProcess, dbSvc *DatabaseService, sshSvc *SSHConfigService, transcripts *Transcripts, sec *SecretService, deps *HostDeps) error {
	svc, err := newAPIClientService(hp.rt.workspaces, sec, hp.rt.appStates, deps)
	if err != nil {
		dbSvc.Close()
		sshSvc.Close()
		return errors.Join(err, transcripts.Close())
	}
	hp.rt.apiClientService = svc
	return nil
}

func newAPIClientService(ws *WorkspaceService, sec *SecretService, state *StateService, deps *HostDeps) (*APIClientService, error) {
	if ws == nil || ws.domain == nil {
		return nil, errcode.New(errcode.InvalidArgument, "workspace service is required for api client")
	}
	var secretPort apiclient.SecretPort
	if sec != nil && sec.store != nil {
		secretPort = apiClientSecretPort{svc: sec}
	}
	var activePort apiclient.ActiveEnvPort
	if state != nil && state.store != nil {
		activePort = apiClientActiveEnvPort{store: state.store, clk: deps.Clock}
	}
	svc, err := apiclient.New(&apiclient.Options{
		Files:     apiClientFilePort{ws: ws.domain},
		Secrets:   secretPort,
		ActiveEnv: activePort,
		Clock:     deps.Clock,
		IDs:       deps.IDs,
		Random:    deps.Random,
	})
	if err != nil {
		return nil, errcode.Wrap(errcode.CodeOf(err), "create api client service", err)
	}
	return &APIClientService{svc: svc}, nil
}

// Engine returns the composed engine for in-process callers/tests.
func (s *APIClientService) Engine() *apiclient.Service { return s.svc }

func requireAPIClientLocalPrincipal(principal string) error {
	if !IsLocalPrincipal(principal) {
		return errcode.New(errcode.PermissionDenied, "only local principals may use the API client")
	}
	return nil
}

func apiErr(op string, err error) error {
	if err == nil {
		return nil
	}
	return errcode.Wrap(errcode.CodeOf(err), op, err)
}

// ListCollections lists collections, requests, broken files and duplicate IDs.
func (s *APIClientService) ListCollections(ctx context.Context, principal, workspaceID, rootName string) (APICollectionListing, error) {
	if err := requireAPIClientLocalPrincipal(principal); err != nil {
		return APICollectionListing{}, err
	}
	out, err := s.svc.ListCollections(ctx, workspaceID, rootName)
	return out, apiErr("list API collections", err)
}

// GetRequest reads one request file and its side body file if present.
func (s *APIClientService) GetRequest(ctx context.Context, principal, workspaceID, rootName, relPath string) (APIRequestRecord, error) {
	if err := requireAPIClientLocalPrincipal(principal); err != nil {
		return APIRequestRecord{}, err
	}
	out, err := s.svc.GetRequest(ctx, workspaceID, rootName, relPath)
	return out, apiErr("get API request", err)
}

// SaveRequest validates and conditionally saves a request file.
func (s *APIClientService) SaveRequest(ctx context.Context, principal, workspaceID, rootName string, in *APISaveRequestInput) (APIRequestRecord, error) {
	if err := requireAPIClientLocalPrincipal(principal); err != nil {
		return APIRequestRecord{}, err
	}
	out, err := s.svc.SaveRequest(ctx, workspaceID, rootName, in)
	return out, apiErr("save API request", err)
}

// DeleteRequest removes a request file conditionally.
func (s *APIClientService) DeleteRequest(ctx context.Context, principal, workspaceID, rootName, relPath, baseVersion string) error {
	if err := requireAPIClientLocalPrincipal(principal); err != nil {
		return err
	}
	return apiErr("delete API request", s.svc.DeleteRequest(ctx, workspaceID, rootName, relPath, baseVersion))
}

// MoveRequest moves a request file within .fugue/api/ preserving its id.
func (s *APIClientService) MoveRequest(ctx context.Context, principal, workspaceID, rootName, fromPath, toPath, baseVersion string) (APIRequestRecord, error) {
	if err := requireAPIClientLocalPrincipal(principal); err != nil {
		return APIRequestRecord{}, err
	}
	out, err := s.svc.MoveRequest(ctx, workspaceID, rootName, fromPath, toPath, baseVersion)
	return out, apiErr("move API request", err)
}

// ListEnvironments lists environment files, isolating broken ones.
func (s *APIClientService) ListEnvironments(ctx context.Context, principal, workspaceID, rootName string) (APIEnvironmentListing, error) {
	if err := requireAPIClientLocalPrincipal(principal); err != nil {
		return APIEnvironmentListing{}, err
	}
	out, err := s.svc.ListEnvironments(ctx, workspaceID, rootName)
	return out, apiErr("list API environments", err)
}

// SaveEnvironment validates and conditionally saves an environment file.
func (s *APIClientService) SaveEnvironment(ctx context.Context, principal, workspaceID, rootName, name, baseVersion string, env *APIEnvironment) (APIEnvironmentRecord, error) {
	if err := requireAPIClientLocalPrincipal(principal); err != nil {
		return APIEnvironmentRecord{}, err
	}
	out, err := s.svc.SaveEnvironment(ctx, workspaceID, rootName, name, baseVersion, env)
	return out, apiErr("save API environment", err)
}

// DeleteEnvironment deletes an environment file conditionally.
func (s *APIClientService) DeleteEnvironment(ctx context.Context, principal, workspaceID, rootName, name, baseVersion string) error {
	if err := requireAPIClientLocalPrincipal(principal); err != nil {
		return err
	}
	return apiErr("delete API environment", s.svc.DeleteEnvironment(ctx, workspaceID, rootName, name, baseVersion))
}

// SetActiveEnvironment stores the workspace's active environment in app state.
func (s *APIClientService) SetActiveEnvironment(ctx context.Context, principal, workspaceID, envName string) error {
	if err := requireAPIClientLocalPrincipal(principal); err != nil {
		return err
	}
	return apiErr("set active API environment", s.svc.SetActiveEnvironment(ctx, workspaceID, envName))
}

// GetActiveEnvironment reads the workspace's active environment from app state.
func (s *APIClientService) GetActiveEnvironment(ctx context.Context, principal, workspaceID string) (string, error) {
	if err := requireAPIClientLocalPrincipal(principal); err != nil {
		return "", err
	}
	out, err := s.svc.GetActiveEnvironment(ctx, workspaceID)
	return out, apiErr("get active API environment", err)
}

// PreviewRequest resolves the display view without touching the vault.
func (s *APIClientService) PreviewRequest(ctx context.Context, principal, workspaceID, rootName, relPath, envName string) (APIDisplayView, error) {
	if err := requireAPIClientLocalPrincipal(principal); err != nil {
		return APIDisplayView{}, err
	}
	out, err := s.svc.PreviewRequest(ctx, workspaceID, rootName, relPath, envName)
	return out, apiErr("preview API request", err)
}

// APIClientService returns the API client service served by the Host API.
func (rt *HostRuntime) APIClientService() (*APIClientService, error) {
	if rt.apiClientService == nil {
		return nil, errcode.New(errcode.Unavailable, "the api client service is unavailable")
	}
	return rt.apiClientService, nil
}

type apiClientFilePort struct{ ws *workspace.Service }

func wrapWorkspaceAPIError(err error) error {
	if err == nil {
		return nil
	}
	code := workspace.CodeOf(err)
	if code == workspace.ErrFileChanged {
		return errcode.Wrap(errcode.WorkspaceFileChanged, "file changed on disk", err)
	}
	if code == workspace.ErrFileNotFound {
		return errcode.Wrap(errcode.WorkspaceFileNotFound, "file not found", err)
	}
	if code == workspace.ErrFileExists {
		return errcode.Wrap(errcode.WorkspaceFileExists, "file already exists", err)
	}
	if code == workspace.ErrFileTooLarge {
		return errcode.Wrap(errcode.WorkspaceFileTooLarge, "file exceeds size limit", err)
	}
	if code == workspace.ErrPathOutsideRoot {
		return errcode.Wrap(errcode.WorkspacePathOutsideRoot, "path is outside workspace root", err)
	}
	if code == workspace.ErrFileReadOnly {
		return errcode.Wrap(errcode.WorkspaceFileReadOnly, "file is read-only", err)
	}
	return err
}

func (p apiClientFilePort) ReadAPIFile(ctx context.Context, workspaceID, rootName, relPath string) (*apiclient.FileRead, error) {
	res, err := p.ws.ReadAPIFile(ctx, workspaceID, rootName, relPath)
	if err != nil {
		return nil, wrapWorkspaceAPIError(err)
	}
	return &apiclient.FileRead{
		Content:   res.Content,
		Truncated: res.Truncated,
		Stamp:     apiclient.FileStamp{Version: res.Stamp.Version, Size: res.Stamp.Size, MtimeNS: res.Stamp.MtimeNS},
	}, nil
}

func (p apiClientFilePort) ListAPITree(ctx context.Context, workspaceID, rootName string, maxEntries int) (apiclient.TreeListing, error) {
	tree, err := p.ws.ListAPITree(ctx, workspaceID, rootName, maxEntries)
	if err != nil {
		return apiclient.TreeListing{}, wrapWorkspaceAPIError(err)
	}
	issues := make([]apiclient.TreeIssue, 0, len(tree.Issues))
	for _, iss := range tree.Issues {
		issues = append(issues, apiclient.TreeIssue{Path: iss.Path, Reason: iss.Reason})
	}
	return apiclient.TreeListing{Files: tree.Files, Issues: issues}, nil
}

func (p apiClientFilePort) WriteAPIFile(ctx context.Context, workspaceID, rootName, relPath, baseVersion, content string) (apiclient.FileStamp, error) {
	stamp, err := p.ws.WriteAPIFile(ctx, workspaceID, rootName, relPath, baseVersion, content)
	if err != nil {
		return apiclient.FileStamp{}, wrapWorkspaceAPIError(err)
	}
	return apiclient.FileStamp{Version: stamp.Version, Size: stamp.Size, MtimeNS: stamp.MtimeNS}, nil
}

func (p apiClientFilePort) DeleteAPIFile(ctx context.Context, workspaceID, rootName, relPath, baseVersion string) error {
	return wrapWorkspaceAPIError(p.ws.DeleteAPIFile(ctx, workspaceID, rootName, relPath, baseVersion))
}

func (p apiClientFilePort) MoveAPIFile(ctx context.Context, workspaceID, rootName, fromRelPath, toRelPath, baseVersion string) (apiclient.FileStamp, error) {
	stamp, err := p.ws.MoveAPIFile(ctx, workspaceID, rootName, fromRelPath, toRelPath, baseVersion)
	if err != nil {
		return apiclient.FileStamp{}, wrapWorkspaceAPIError(err)
	}
	return apiclient.FileStamp{Version: stamp.Version, Size: stamp.Size, MtimeNS: stamp.MtimeNS}, nil
}

type apiClientSecretPort struct{ svc *SecretService }

func (p apiClientSecretPort) OpenSecret(ctx context.Context, workspaceID, scope, ref string) (redact.Secret, error) {
	if err := p.svc.RequireUnlocked(); err != nil {
		return redact.Secret{}, errcode.New(errcode.APIClientVaultLocked, "vault is locked")
	}
	for _, sc := range secretSearchScopes(workspaceID, scope) {
		sec, found, err := p.openSecretInScope(ctx, sc[0], sc[1], ref)
		if err != nil {
			return redact.Secret{}, err
		}
		if found {
			return sec, nil
		}
	}
	return redact.Secret{}, errcode.New(errcode.APIClientSecretNotFound, "secret not found")
}

func secretSearchScopes(workspaceID, scope string) [][2]string {
	if scope == secretstore.ScopeGlobal {
		return [][2]string{{secretstore.ScopeGlobal, ""}}
	}
	if scope == secretstore.ScopeWorkspace {
		return [][2]string{{secretstore.ScopeWorkspace, workspaceID}}
	}
	var scopes [][2]string
	if workspaceID != "" {
		scopes = append(scopes, [2]string{secretstore.ScopeWorkspace, workspaceID})
	}
	return append(scopes, [2]string{secretstore.ScopeGlobal, ""})
}

func (p apiClientSecretPort) openSecretInScope(ctx context.Context, scopeKind, scopeID, ref string) (redact.Secret, bool, error) {
	list, err := p.svc.store.ListSecrets(ctx, scopeKind, scopeID)
	if err != nil {
		return redact.Secret{}, false, apiErr("list secrets for api client", err)
	}
	for i := range list {
		if list[i].Name != ref {
			continue
		}
		raw, oerr := p.svc.store.OpenSecretValue(ctx, list[i].SecretID)
		if oerr != nil {
			if errcode.CodeOf(oerr) == errcode.FailedPrecondition {
				return redact.Secret{}, false, errcode.New(errcode.APIClientVaultLocked, "vault is locked")
			}
			return redact.Secret{}, false, errcode.New(errcode.APIClientSecretNotFound, "secret could not be opened")
		}
		sec := redact.NewSecret(string(raw))
		clear(raw)
		return sec, true, nil
	}
	return redact.Secret{}, false, nil
}

type apiClientActiveEnvPort struct {
	store *appstate.Store
	clk   clock.Clock
}

func (p apiClientActiveEnvPort) GetActiveEnvironment(ctx context.Context, workspaceID string) (string, error) {
	name, err := p.store.GetAPIActiveEnvironment(ctx, workspaceID)
	return name, apiErr("get active API environment", err)
}

func (p apiClientActiveEnvPort) SetActiveEnvironment(ctx context.Context, workspaceID, envName string) error {
	clk := p.clk
	if clk == nil {
		clk = clock.Real{}
	}
	return apiErr("set active API environment", p.store.SetAPIActiveEnvironment(ctx, workspaceID, envName, clk.Now().UTC()))
}

func (p apiClientActiveEnvPort) ClearActiveEnvironmentIf(ctx context.Context, workspaceID, expected string) error {
	return apiErr("clear active API environment", p.store.ClearAPIActiveEnvironmentIf(ctx, workspaceID, expected))
}
