package app

import (
	"context"
	"errors"

	"github.com/syurodev/fugue/internal/apiclient"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/storage"
	"github.com/syurodev/fugue/internal/vault"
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
	// APISendInput is the input to Send.
	APISendInput = apiclient.SendInput
	// APISaveGrantInput is the input to RegisterSaveGrant.
	APISaveGrantInput = apiclient.SaveGrantInput
	// APISaveGrant is the token returned by RegisterSaveGrant.
	APISaveGrant = apiclient.SaveGrant
	// APIExchangeEvent is one event emitted on a Send stream.
	APIExchangeEvent = apiclient.ExchangeEvent
	// APISecretBinding is an approved secret variable binding (AC-21).
	APISecretBinding = apiclient.SecretBinding
	// APIPhaseTimings reports per-phase elapsed milliseconds.
	APIPhaseTimings = apiclient.PhaseTimings
	// APIRedirectHop records one redirect hop.
	APIRedirectHop = apiclient.RedirectHop
	// APIWarningItem describes one user confirmation warning.
	APIWarningItem = apiclient.WarningItem
	// APIHistorySummary holds plain metadata of one recorded exchange.
	APIHistorySummary = apiclient.HistorySummary
	// APIHistoryEntry is one unsealed exchange history record.
	APIHistoryEntry = apiclient.HistoryEntry
	// APIHistoryListing is one page of history summaries.
	APIHistoryListing = apiclient.HistoryListing
	// APIPendingSecret identifies a secret-looking value extracted by ParseCurl.
	APIPendingSecret = apiclient.PendingSecret
	// APIParseCurlResult is the draft request produced by ParseCurl.
	APIParseCurlResult = apiclient.ParseCurlResult
	// APIExportCurlResult holds the formatted curl command and secret variable names.
	APIExportCurlResult = apiclient.ExportCurlResult
	// APIProtocolCapabilities describes protocol feature support.
	APIProtocolCapabilities = apiclient.ProtocolCapabilities
	// APIProtocolInfo describes one supported protocol.
	APIProtocolInfo = apiclient.ProtocolInfo
)

// moduleServices groups the database and API client service pointers embedded
// into HostRuntime.
type moduleServices struct {
	databaseService  *DatabaseService
	apiClientService *APIClientService
	argocdService    *ArgoCDService
}

// APIClientService composes internal/apiclient behind the Host API with
// local-principal enforcement (api-client.mdx §11).
type APIClientService struct {
	svc        *apiclient.Service
	unregVault func()
}

// Close cancels in-flight exchanges, clears cookies, and unregisters the vault
// lock guard.
func (s *APIClientService) Close() {
	if s == nil {
		return
	}
	if s.unregVault != nil {
		s.unregVault()
	}
	s.svc.Close()
}

func initAPIClient(hp *HostProcess, store *storage.Store, dbSvc *DatabaseService, sshSvc *SSHConfigService, transcripts *Transcripts, v *vault.Service, sec *SecretService, deps *HostDeps) error {
	svc, err := newAPIClientService(hp.rt.workspaces, store, v, sec, hp.rt.appStates, deps, hp.rt.goTask)
	if err != nil {
		dbSvc.Close()
		sshSvc.Close()
		return errors.Join(err, transcripts.Close())
	}
	hp.rt.apiClientService = svc
	return nil
}

func newAPIClientService(ws *WorkspaceService, store *storage.Store, v *vault.Service, sec *SecretService, state *StateService, deps *HostDeps, goTask func(name string, fn func(context.Context) error) *supervise.Task) (*APIClientService, error) {
	if ws == nil || ws.domain == nil {
		return nil, errcode.New(errcode.InvalidArgument, "workspace service is required for api client")
	}
	var secretPort apiclient.SecretPort
	if sec != nil && sec.store != nil {
		secretPort = apiClientSecretPort{svc: sec}
	}
	var activePort apiclient.ActiveEnvPort
	var bindingPort apiclient.SecretBindingPort
	if state != nil && state.store != nil {
		activePort = apiClientActiveEnvPort{store: state.store, clk: deps.Clock}
		bindingPort = apiClientSecretBindingPort{store: state.store, clk: deps.Clock}
	}
	opts := &apiclient.Options{
		Files:          apiClientFilePort{ws: ws.domain},
		Secrets:        secretPort,
		ActiveEnv:      activePort,
		WorkspaceFiles: apiClientWorkspaceFilePort{ws: ws.domain},
		SecretBindings: bindingPort,
		Vault:          v,
		Go:             goTask,
		Clock:          deps.Clock,
		IDs:            deps.IDs,
		Random:         deps.Random,
	}
	if store != nil {
		opts.DB = store.DB()
	}
	svc, err := apiclient.New(opts)
	if err != nil {
		return nil, errcode.Wrap(errcode.CodeOf(err), "create api client service", err)
	}
	var unreg func()
	if v != nil {
		unreg = v.RegisterLockGuard(func(snap vault.Snapshot) {
			if snap.State != vault.StateUnlocked {
				svc.OnVaultLock()
				return
			}
			svc.OnVaultUnlock()
		})
	}
	return &APIClientService{svc: svc, unregVault: unreg}, nil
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

// Send executes an HTTP request and streams ordered Exchange events.
func (s *APIClientService) Send(ctx context.Context, principal string, in *APISendInput, emit func(APIExchangeEvent) error) error {
	if err := requireAPIClientLocalPrincipal(principal); err != nil {
		return err
	}
	return apiErr("send API request", s.svc.Send(ctx, in, emit))
}

// Cancel stops an active exchange immediately.
func (s *APIClientService) Cancel(principal, exchangeID string) (bool, error) {
	if err := requireAPIClientLocalPrincipal(principal); err != nil {
		return false, err
	}
	return s.svc.Cancel(exchangeID), nil
}

// ClearCookies clears in-memory cookies for (workspaceID, envName).
func (s *APIClientService) ClearCookies(principal, workspaceID, envName string) error {
	if err := requireAPIClientLocalPrincipal(principal); err != nil {
		return err
	}
	s.svc.ClearCookies(workspaceID, envName)
	return nil
}

// RegisterSaveGrant validates a save-dialog path and mints a one-shot,
// connection-bound token. UI (app principal) only.
func (s *APIClientService) RegisterSaveGrant(principal string, in *APISaveGrantInput) (APISaveGrant, error) {
	if !IsAppPrincipal(principal) {
		return APISaveGrant{}, errcode.New(errcode.PermissionDenied, "only the app client may register response save grants")
	}
	out, err := s.svc.RegisterSaveGrant(in)
	return out, apiErr("register API response save grant", err)
}

// ListSecretBindings returns approved AC-21 secret bindings. UI (app principal) only.
func (s *APIClientService) ListSecretBindings(ctx context.Context, principal, workspaceID, rootName, envName string) ([]APISecretBinding, error) {
	if !IsAppPrincipal(principal) {
		return nil, errcode.New(errcode.PermissionDenied, "only the app client may list secret binding approvals")
	}
	out, err := s.svc.ListSecretBindings(ctx, workspaceID, rootName, envName)
	return out, apiErr("list API secret bindings", err)
}

// ApproveSecretBinding records user approval for one AC-21 secret binding. UI (app principal) only.
func (s *APIClientService) ApproveSecretBinding(ctx context.Context, principal string, b *APISecretBinding) error {
	if !IsAppPrincipal(principal) {
		return errcode.New(errcode.PermissionDenied, "only the app client may approve secret bindings")
	}
	return apiErr("approve API secret binding", s.svc.ApproveSecretBinding(ctx, b))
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
	if code == workspace.ErrPathDenied {
		return errcode.Wrap(errcode.WorkspacePathDenied, "path is denied", err)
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
