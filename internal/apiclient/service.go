package apiclient

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"path"
	"sort"
	"strings"
	"sync"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
)

// Options configures Service.
type Options struct {
	Files            FilePort
	Secrets          SecretPort
	ActiveEnv        ActiveEnvPort
	WorkspaceFiles   WorkspaceFilePort
	SecretBindings   SecretBindingPort
	Resolver         HostResolver
	Clock            clock.Clock
	IDs              ids.Generator
	Random           ids.Random
	Logger           *slog.Logger
	PreviewCapBytes  int64
	MaxResponseBytes int64
}

// Service coordinates collection/environment storage, validation, variable
// resolution, active environment state, HTTP exchange execution, cookies, and
// secret binding approvals for the API client module.
type Service struct {
	files            FilePort
	secrets          SecretPort
	activeEnv        ActiveEnvPort
	wsFiles          WorkspaceFilePort
	secretBindings   SecretBindingPort
	resolver         *Resolver
	ids              ids.Generator
	rng              ids.Random
	clk              clock.Clock
	logger           *slog.Logger
	egress           *Egress
	cookies          *cookieStore
	grants           *saveGrants
	warnTokens       *warningTokens
	transport        Transport
	previewCapBytes  int64
	maxResponseBytes int64

	sendMu     sync.Mutex
	exchanges  map[string]context.CancelFunc
	wsInflight map[string]int
}

// New constructs a Service.
func New(opts *Options) (*Service, error) {
	if opts == nil || opts.Files == nil {
		return nil, errcode.New(errcode.InvalidArgument, "file port is required")
	}
	clk := opts.Clock
	if clk == nil {
		clk = clock.Real{}
	}
	rng := opts.Random
	if rng == nil {
		rng = ids.CryptoRandom{}
	}
	gen := opts.IDs
	if gen == nil {
		gen = ids.NewUUIDv7(clk, rng)
	}
	logger := opts.Logger
	if logger == nil {
		logger = slog.Default()
	}
	egress := NewEgress(opts.Resolver, clk)
	cookies := newCookieStore()
	previewCap := opts.PreviewCapBytes
	if previewCap <= 0 {
		previewCap = DefaultPreviewCapBytes
	}
	maxResp := opts.MaxResponseBytes
	if maxResp <= 0 {
		maxResp = DefaultMaxResponseBytes
	}
	return &Service{
		files:            opts.Files,
		secrets:          opts.Secrets,
		activeEnv:        opts.ActiveEnv,
		wsFiles:          opts.WorkspaceFiles,
		secretBindings:   opts.SecretBindings,
		resolver:         NewResolver(clk, gen, randomIntFromPort(rng)),
		ids:              gen,
		rng:              rng,
		clk:              clk,
		logger:           logger,
		egress:           egress,
		cookies:          cookies,
		grants:           newSaveGrants(),
		warnTokens:       newWarningTokens(),
		transport:        NewHTTPTransport(egress, cookies, clk),
		previewCapBytes:  previewCap,
		maxResponseBytes: maxResp,
		exchanges:        make(map[string]context.CancelFunc),
		wsInflight:       make(map[string]int),
	}, nil
}

// RequestSummary is one request entry returned by ListCollections.
type RequestSummary struct {
	Path     string
	ID       string
	Name     string
	Protocol string
	Method   string
	Stamp    FileStamp
}

// FolderRecord is one parsed collection.yaml entry.
type FolderRecord struct {
	Path   string
	Stamp  FileStamp
	Folder Folder
}

// DuplicateID flags two or more request files sharing the same UUID.
type DuplicateID struct {
	ID    string
	Paths []string
}

// CollectionListing is returned by ListCollections.
type CollectionListing struct {
	Folders      []FolderRecord
	Requests     []RequestSummary
	BrokenFiles  []FileIssue
	DuplicateIDs []DuplicateID
}

// RequestRecord is returned by GetRequest and SaveRequest.
type RequestRecord struct {
	Path    string
	Stamp   FileStamp
	Request Request
}

// SaveRequestInput is the input to SaveRequest.
type SaveRequestInput struct {
	Path        string
	BaseVersion string
	Request     Request
}

// EnvironmentRecord is returned by ListEnvironments and SaveEnvironment.
type EnvironmentRecord struct {
	Path        string
	Name        string
	Stamp       FileStamp
	Environment Environment
}

// EnvironmentListing is returned by ListEnvironments.
type EnvironmentListing struct {
	Environments []EnvironmentRecord
	BrokenFiles  []FileIssue
}

// ListCollections walks .fugue/api/ without making any network access,
// isolates broken files, flags duplicate IDs, and enforces MaxRequestsPerCollection.
func (s *Service) ListCollections(ctx context.Context, workspaceID, rootName string) (CollectionListing, error) {
	// Allow extra room for collection.yaml, environments/*.yaml and side body files.
	tree, err := s.files.ListAPITree(ctx, workspaceID, rootName, MaxRequestsPerCollection*3+256)
	if err != nil {
		return CollectionListing{}, mapFileErr("list API collection", err)
	}
	var out CollectionListing
	for _, iss := range tree.Issues {
		if isEnvironmentsPath(iss.Path) {
			continue
		}
		out.BrokenFiles = append(out.BrokenFiles, FileIssue{
			Path:    iss.Path,
			Code:    errcode.APIClientInvalid,
			Message: iss.Reason,
		})
	}
	idPaths := make(map[string][]string)
	requestCount := 0
	for _, rel := range tree.Files {
		if isEnvironmentsPath(rel) {
			continue
		}
		if err := s.collectEntry(ctx, workspaceID, rootName, rel, &out, idPaths, &requestCount); err != nil {
			return CollectionListing{}, err
		}
	}
	out.DuplicateIDs = collectDuplicateIDs(idPaths)
	return out, nil
}

func (s *Service) collectEntry(ctx context.Context, workspaceID, rootName, rel string, out *CollectionListing, idPaths map[string][]string, requestCount *int) error {
	base := path.Base(rel)
	switch {
	case base == CollectionFileName:
		s.collectFolder(ctx, workspaceID, rootName, rel, out)
		return nil
	case strings.HasSuffix(base, RequestFileSuffix):
		*requestCount++
		if *requestCount > MaxRequestsPerCollection {
			return errcode.New(errcode.APIClientLimitExceeded, fmt.Sprintf("collection exceeds maximum of %d requests", MaxRequestsPerCollection))
		}
		s.collectRequest(ctx, workspaceID, rootName, rel, out, idPaths)
		return nil
	default:
		return nil
	}
}

func (s *Service) collectFolder(ctx context.Context, workspaceID, rootName, rel string, out *CollectionListing) {
	read, err := s.files.ReadAPIFile(ctx, workspaceID, rootName, rel)
	if err != nil {
		out.BrokenFiles = append(out.BrokenFiles, issueFromErr(rel, err))
		return
	}
	folder, err := ParseFolder([]byte(read.Content))
	if err != nil {
		out.BrokenFiles = append(out.BrokenFiles, issueFromErr(rel, err))
		return
	}
	out.Folders = append(out.Folders, FolderRecord{Path: rel, Stamp: read.Stamp, Folder: folder})
}

func (s *Service) collectRequest(ctx context.Context, workspaceID, rootName, rel string, out *CollectionListing, idPaths map[string][]string) {
	read, err := s.files.ReadAPIFile(ctx, workspaceID, rootName, rel)
	if err != nil {
		out.BrokenFiles = append(out.BrokenFiles, issueFromErr(rel, err))
		return
	}
	req, err := ParseRequest([]byte(read.Content))
	if err != nil {
		out.BrokenFiles = append(out.BrokenFiles, issueFromErr(rel, err))
		return
	}
	method := ""
	if ht, ok := httpTargetOf(&req); ok {
		method = ht.Method
	}
	out.Requests = append(out.Requests, RequestSummary{
		Path: rel, ID: req.ID, Name: req.Name, Protocol: req.Protocol, Method: method, Stamp: read.Stamp,
	})
	if req.ID != "" {
		idPaths[req.ID] = append(idPaths[req.ID], rel)
	}
}

func collectDuplicateIDs(idPaths map[string][]string) []DuplicateID {
	var out []DuplicateID
	for id, paths := range idPaths {
		if len(paths) > 1 {
			sort.Strings(paths)
			out = append(out, DuplicateID{ID: id, Paths: paths})
		}
	}
	sort.Slice(out, func(i, j int) bool { return out[i].ID < out[j].ID })
	return out
}

// GetRequest reads one request file and loads its side body file if referenced.
func (s *Service) GetRequest(ctx context.Context, workspaceID, rootName, relPath string) (RequestRecord, error) {
	if err := validateRequestPath(relPath); err != nil {
		return RequestRecord{}, err
	}
	read, err := s.files.ReadAPIFile(ctx, workspaceID, rootName, relPath)
	if err != nil {
		return RequestRecord{}, mapFileErr("read request", err)
	}
	req, err := ParseRequest([]byte(read.Content))
	if err != nil {
		return RequestRecord{}, err
	}
	if ht, ok := httpTargetOf(&req); ok && ht.Body != nil && ht.Body.BodyFile != "" {
		sidePath := path.Join(path.Dir(relPath), ht.Body.BodyFile)
		side, serr := s.files.ReadAPIFile(ctx, workspaceID, rootName, sidePath)
		if serr != nil {
			return RequestRecord{}, mapFileErr("read side body file", serr)
		}
		ht.Body.Text = side.Content
		req.Target = ht
	}
	return RequestRecord{Path: relPath, Stamp: read.Stamp, Request: req}, nil
}

// SaveRequest validates and saves a request YAML file conditionally with
// baseVersion. Inline bodies above SideBodyThresholdBytes (256 KiB) are stored
// in a side file next to the request YAML.
func (s *Service) SaveRequest(ctx context.Context, workspaceID, rootName string, in *SaveRequestInput) (RequestRecord, error) {
	req, err := s.prepareSaveRequest(in)
	if err != nil {
		return RequestRecord{}, err
	}
	oldSideName, err := s.existingSideBodyName(ctx, workspaceID, rootName, in.Path, in.BaseVersion)
	if err != nil {
		return RequestRecord{}, err
	}
	newSideName, newSideText := prepareRequestBody(&req, in.Path)
	data, err := MarshalRequest(&req)
	if err != nil {
		return RequestRecord{}, err
	}
	// Write the request YAML first so a conflict leaves any existing side file untouched.
	stamp, err := s.files.WriteAPIFile(ctx, workspaceID, rootName, in.Path, in.BaseVersion, string(data))
	if err != nil {
		return RequestRecord{}, mapFileErr("save request", err)
	}
	if err := s.syncSideBodyFiles(ctx, workspaceID, rootName, in.Path, oldSideName, newSideName, newSideText); err != nil {
		return RequestRecord{}, err
	}
	return RequestRecord{Path: in.Path, Stamp: stamp, Request: req}, nil
}

func (s *Service) prepareSaveRequest(in *SaveRequestInput) (Request, error) {
	if in == nil {
		return Request{}, errcode.New(errcode.APIClientInvalid, "save request input is required")
	}
	if err := validateRequestPath(in.Path); err != nil {
		return Request{}, err
	}
	req := in.Request
	if req.Schema == 0 {
		req.Schema = CurrentSchemaVersion
	}
	if req.ID == "" {
		id, err := s.ids.NewID()
		if err != nil {
			return Request{}, errcode.Wrap(errcode.Internal, "generate request id", err)
		}
		req.ID = id
	}
	if err := ValidateRequest(&req); err != nil {
		return Request{}, err
	}
	if ht, ok := httpTargetOf(&req); ok && ht.Body != nil && len(ht.Body.Text) > MaxFileBytes {
		return Request{}, errcode.New(errcode.APIClientLimitExceeded, "request body exceeds maximum size")
	}
	return req, nil
}

func (s *Service) syncSideBodyFiles(ctx context.Context, workspaceID, rootName, reqPath, oldSideName, newSideName, newSideText string) error {
	if newSideName != "" {
		if err := s.writeSideBodyFile(ctx, workspaceID, rootName, reqPath, newSideName, newSideText); err != nil {
			return err
		}
	}
	if oldSideName != "" && oldSideName != newSideName {
		return s.deleteSideBodyIfPresent(ctx, workspaceID, rootName, reqPath, oldSideName)
	}
	return nil
}

func sideBodyFileName(reqPath, kind string) string {
	base := path.Base(reqPath)
	slug := strings.TrimSuffix(base, RequestFileSuffix)
	ext := "txt"
	switch kind {
	case BodyJSON:
		ext = "json"
	case BodyXML:
		ext = "xml"
	}
	return slug + ".body." + ext
}

// DeleteRequest removes a request file conditionally with baseVersion. If the
// request references a side body file, it removes that file as well.
func (s *Service) DeleteRequest(ctx context.Context, workspaceID, rootName, relPath, baseVersion string) error {
	if err := validateRequestPath(relPath); err != nil {
		return err
	}
	var sideName string
	if read, err := s.files.ReadAPIFile(ctx, workspaceID, rootName, relPath); err == nil {
		if req, perr := ParseRequest([]byte(read.Content)); perr == nil {
			if ht, ok := httpTargetOf(&req); ok && ht.Body != nil {
				sideName = ht.Body.BodyFile
			}
		}
	}
	if err := s.files.DeleteAPIFile(ctx, workspaceID, rootName, relPath, baseVersion); err != nil {
		return mapFileErr("delete request", err)
	}
	return s.deleteSideBodyIfPresent(ctx, workspaceID, rootName, relPath, sideName)
}

// MoveRequest moves a request file (and its side body file, if any) inside
// .fugue/api/, preserving the request's stable UUID id.
func (s *Service) MoveRequest(ctx context.Context, workspaceID, rootName, fromPath, toPath, baseVersion string) (RequestRecord, error) {
	if err := validateRequestPath(fromPath); err != nil {
		return RequestRecord{}, err
	}
	if err := validateRequestPath(toPath); err != nil {
		return RequestRecord{}, err
	}
	read, err := s.files.ReadAPIFile(ctx, workspaceID, rootName, fromPath)
	if err != nil {
		return RequestRecord{}, mapFileErr("read request", err)
	}
	if baseVersion != "" && read.Stamp.Version != baseVersion {
		return RequestRecord{}, errcode.New(errcode.APIClientConflict, "move request: file changed on disk")
	}
	req, err := ParseRequest([]byte(read.Content))
	if err != nil {
		return RequestRecord{}, err
	}
	stamp, err := s.files.MoveAPIFile(ctx, workspaceID, rootName, fromPath, toPath, baseVersion)
	if err != nil {
		return RequestRecord{}, mapFileErr("move request", err)
	}
	if err := s.moveSideBodyFile(ctx, workspaceID, rootName, fromPath, toPath, &req, stamp.Version); err != nil {
		return RequestRecord{}, err
	}
	return RequestRecord{Path: toPath, Stamp: stamp, Request: req}, nil
}

func (s *Service) moveSideBodyFile(ctx context.Context, workspaceID, rootName, fromPath, toPath string, req *Request, movedVersion string) error {
	ht, ok := httpTargetOf(req)
	if !ok || ht.Body == nil || ht.Body.BodyFile == "" {
		return nil
	}
	oldSide := path.Join(path.Dir(fromPath), ht.Body.BodyFile)
	newSide := path.Join(path.Dir(toPath), ht.Body.BodyFile)
	if oldSide == newSide {
		return nil
	}
	if _, merr := s.files.MoveAPIFile(ctx, workspaceID, rootName, oldSide, newSide, ""); merr != nil {
		if _, rbErr := s.files.MoveAPIFile(ctx, workspaceID, rootName, toPath, fromPath, movedVersion); rbErr != nil {
			return errors.Join(mapFileErr("move side body file", merr), mapFileErr("rollback request move", rbErr))
		}
		return mapFileErr("move side body file", merr)
	}
	return nil
}

// PreviewRequest resolves a request into the display view using the requested
// environment (or the workspace's active environment when envName is empty).
// Secret variables remain {{name}}; the vault is never accessed.
func (s *Service) PreviewRequest(ctx context.Context, workspaceID, rootName, relPath, envName string) (DisplayView, error) {
	rec, err := s.GetRequest(ctx, workspaceID, rootName, relPath)
	if err != nil {
		return DisplayView{}, err
	}
	folders, err := s.loadFolderChain(ctx, workspaceID, rootName, path.Dir(relPath))
	if err != nil {
		return DisplayView{}, err
	}
	fromActive := false
	if envName == "" && s.activeEnv != nil {
		active, aerr := s.activeEnv.GetActiveEnvironment(ctx, workspaceID)
		if aerr != nil {
			return DisplayView{}, errcode.Wrap(errcode.CodeOf(aerr), "get active environment", aerr)
		}
		envName = active
		fromActive = active != ""
	}
	var env *Environment
	if envName != "" {
		parsed, found, perr := s.loadPreviewEnvironment(ctx, workspaceID, rootName, envName, fromActive)
		if perr != nil {
			return DisplayView{}, perr
		}
		if found {
			env = &parsed
		}
	}
	return s.resolver.ResolveDisplay(&rec.Request, folders, env)
}

func (s *Service) loadPreviewEnvironment(ctx context.Context, workspaceID, rootName, envName string, fromActive bool) (Environment, bool, error) {
	slug, serr := cleanEnvFileName(envName)
	if serr != nil {
		return Environment{}, false, serr
	}
	read, rerr := s.files.ReadAPIFile(ctx, workspaceID, rootName, EnvironmentsDir+"/"+slug+".yaml")
	if rerr != nil {
		if fromActive && isNotFoundErr(rerr) {
			return Environment{}, false, nil
		}
		return Environment{}, false, mapFileErr("read environment", rerr)
	}
	parsed, perr := ParseEnvironment([]byte(read.Content))
	if perr != nil {
		return Environment{}, false, perr
	}
	return parsed, true, nil
}
