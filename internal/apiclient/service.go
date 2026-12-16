package apiclient

import (
	"context"
	"errors"
	"fmt"
	"path"
	"sort"
	"strings"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
)

// Options configures Service.
type Options struct {
	Files     FilePort
	Secrets   SecretPort
	ActiveEnv ActiveEnvPort
	Clock     clock.Clock
	IDs       ids.Generator
}

// Service coordinates collection/environment storage, validation, variable
// resolution, and active environment state for the API client module.
type Service struct {
	files     FilePort
	secrets   SecretPort
	activeEnv ActiveEnvPort
	resolver  *Resolver
	ids       ids.Generator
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
	gen := opts.IDs
	if gen == nil {
		gen = ids.NewUUIDv7(clk, ids.CryptoRandom{})
	}
	return &Service{
		files:     opts.Files,
		secrets:   opts.Secrets,
		activeEnv: opts.ActiveEnv,
		resolver:  NewResolver(clk, gen, nil),
		ids:       gen,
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
		if strings.HasPrefix(iss.Path, EnvironmentsDir+"/") {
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
		if strings.HasPrefix(rel, EnvironmentsDir+"/") {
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
	req := in.Request
	if req.Schema == 0 {
		req.Schema = CurrentSchemaVersion
	}
	if req.ID == "" {
		id, err := s.ids.NewID()
		if err != nil {
			return RequestRecord{}, errcode.Wrap(errcode.Internal, "generate request id", err)
		}
		req.ID = id
	}
	if err := ValidateRequest(&req); err != nil {
		return RequestRecord{}, err
	}
	if ht, ok := httpTargetOf(&req); ok && ht.Body != nil && len(ht.Body.Text) > SideBodyThresholdBytes {
		sideName := sideBodyFileName(in.Path, ht.Body.Kind)
		sidePath := path.Join(path.Dir(in.Path), sideName)
		base := ""
		if existing, rerr := s.files.ReadAPIFile(ctx, workspaceID, rootName, sidePath); rerr == nil {
			base = existing.Stamp.Version
		}
		if _, werr := s.files.WriteAPIFile(ctx, workspaceID, rootName, sidePath, base, ht.Body.Text); werr != nil {
			return RequestRecord{}, mapFileErr("write side body file", werr)
		}
		bodyCopy := *ht.Body
		bodyCopy.BodyFile = sideName
		bodyCopy.Text = ""
		ht.Body = &bodyCopy
		req.Target = ht
	}
	data, err := MarshalRequest(&req)
	if err != nil {
		return RequestRecord{}, err
	}
	stamp, err := s.files.WriteAPIFile(ctx, workspaceID, rootName, in.Path, in.BaseVersion, string(data))
	if err != nil {
		return RequestRecord{}, mapFileErr("save request", err)
	}
	return RequestRecord{Path: in.Path, Stamp: stamp, Request: req}, nil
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
	var sidePath string
	if read, err := s.files.ReadAPIFile(ctx, workspaceID, rootName, relPath); err == nil {
		if req, perr := ParseRequest([]byte(read.Content)); perr == nil {
			if ht, ok := httpTargetOf(&req); ok && ht.Body != nil && ht.Body.BodyFile != "" {
				sidePath = path.Join(path.Dir(relPath), ht.Body.BodyFile)
			}
		}
	}
	if err := s.files.DeleteAPIFile(ctx, workspaceID, rootName, relPath, baseVersion); err != nil {
		return mapFileErr("delete request", err)
	}
	if sidePath != "" {
		if err := s.files.DeleteAPIFile(ctx, workspaceID, rootName, sidePath, ""); err != nil && errcode.CodeOf(err) != errcode.WorkspaceFileNotFound && errcode.CodeOf(err) != errcode.APIClientNotFound {
			return mapFileErr("delete side body file", err)
		}
	}
	return nil
}

// MoveRequest moves a request file (and its side body file, if any) inside
// .fugue/api/, preserving the request's stable UUID id.
func (s *Service) MoveRequest(ctx context.Context, workspaceID, rootName, fromPath, toPath, baseVersion string) (RequestRecord, error) {
	stamp, err := s.files.MoveAPIFile(ctx, workspaceID, rootName, fromPath, toPath, baseVersion)
	if err != nil {
		return RequestRecord{}, mapFileErr("move request", err)
	}
	read, err := s.files.ReadAPIFile(ctx, workspaceID, rootName, toPath)
	if err != nil {
		return RequestRecord{}, mapFileErr("read moved request", err)
	}
	req, err := ParseRequest([]byte(read.Content))
	if err != nil {
		return RequestRecord{}, err
	}
	if ht, ok := httpTargetOf(&req); ok && ht.Body != nil && ht.Body.BodyFile != "" {
		oldSide := path.Join(path.Dir(fromPath), ht.Body.BodyFile)
		newSide := path.Join(path.Dir(toPath), ht.Body.BodyFile)
		if oldSide != newSide {
			if _, merr := s.files.MoveAPIFile(ctx, workspaceID, rootName, oldSide, newSide, ""); merr != nil {
				return RequestRecord{}, mapFileErr("move side body file", merr)
			}
		}
	}
	return RequestRecord{Path: toPath, Stamp: stamp, Request: req}, nil
}

// PreviewRequest resolves a request into the display view using the requested
// environment (or the workspace's active environment when envName is empty).
// Secret variables remain {{name}}; the vault is never accessed.
func (s *Service) PreviewRequest(ctx context.Context, workspaceID, rootName, relPath, envName string) (DisplayView, error) {
	rec, err := s.GetRequest(ctx, workspaceID, rootName, relPath)
	if err != nil {
		return DisplayView{}, err
	}
	folders := s.loadFolderChain(ctx, workspaceID, rootName, path.Dir(relPath))
	if envName == "" && s.activeEnv != nil {
		active, aerr := s.activeEnv.GetActiveEnvironment(ctx, workspaceID)
		if aerr != nil {
			return DisplayView{}, errcode.Wrap(errcode.CodeOf(aerr), "get active environment", aerr)
		}
		envName = active
	}
	var env *Environment
	if envName != "" {
		slug, serr := cleanEnvFileName(envName)
		if serr != nil {
			return DisplayView{}, serr
		}
		read, rerr := s.files.ReadAPIFile(ctx, workspaceID, rootName, EnvironmentsDir+"/"+slug+".yaml")
		if rerr != nil {
			return DisplayView{}, mapFileErr("read environment", rerr)
		}
		parsed, perr := ParseEnvironment([]byte(read.Content))
		if perr != nil {
			return DisplayView{}, perr
		}
		env = &parsed
	}
	return s.resolver.ResolveDisplay(&rec.Request, folders, env)
}

// loadFolderChain loads collection.yaml files from .fugue/api down to dir.
func (s *Service) loadFolderChain(ctx context.Context, workspaceID, rootName, dir string) []Folder {
	dir = path.Clean(dir)
	if dir != APIRootDir && !strings.HasPrefix(dir, APIRootDir+"/") {
		return nil
	}
	var dirs []string
	cur := dir
	for {
		dirs = append(dirs, cur)
		if cur == APIRootDir {
			break
		}
		parent := path.Dir(cur)
		if parent == cur || (!strings.HasPrefix(parent, APIRootDir+"/") && parent != APIRootDir) {
			break
		}
		cur = parent
	}
	var chain []Folder
	for i := len(dirs) - 1; i >= 0; i-- {
		read, err := s.files.ReadAPIFile(ctx, workspaceID, rootName, path.Join(dirs[i], CollectionFileName))
		if err != nil {
			continue
		}
		f, err := ParseFolder([]byte(read.Content))
		if err != nil {
			continue
		}
		chain = append(chain, f)
	}
	return chain
}

func issueFromErr(rel string, err error) FileIssue {
	var pe *ParseError
	line := 0
	if errors.As(err, &pe) {
		line = pe.Line()
	}
	code := errcode.CodeOf(err)
	if code == "" || code == errcode.Internal {
		code = errcode.APIClientInvalid
	}
	_, msg := errcode.Expose(err)
	return FileIssue{Path: rel, Line: line, Code: code, Message: msg}
}

func mapFileErr(op string, err error) error {
	if err == nil {
		return nil
	}
	code := errcode.CodeOf(err)
	if code == errcode.WorkspaceFileChanged {
		return errcode.Wrap(errcode.APIClientConflict, op+": file changed on disk", err)
	}
	if code == errcode.WorkspaceFileNotFound {
		return errcode.Wrap(errcode.APIClientNotFound, op+": file not found", err)
	}
	if code == errcode.WorkspaceFileExists {
		return errcode.Wrap(errcode.APIClientConflict, op+": destination already exists", err)
	}
	if code == errcode.WorkspaceFileTooLarge {
		return errcode.Wrap(errcode.APIClientLimitExceeded, op+": file exceeds size limit", err)
	}
	return err
}
