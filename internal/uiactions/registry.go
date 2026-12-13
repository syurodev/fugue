package uiactions

import (
	"fmt"
	"slices"
	"strings"
	"sync"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// registrationMessage starts every registration error; it carries no value.
const registrationMessage = "the screen registration is not valid"

// isSecretWord reports the whole words (split at underscores) that mark a name
// as a secret field. "key_material" is two words in a row, checked separately.
func isSecretWord(w string) bool {
	switch w {
	case "passphrase", "password", "token", "secret", "keymaterial":
		return true
	}
	return false
}

// IsSecretName reports whether a field name looks like a secret: one of the
// words passphrase, password, token, secret or key material, as a whole word
// of the name split at underscores (UIA-05). It runs at registration and at
// prefill, so a misconfigured registry still cannot open a path for a secret.
func IsSecretName(name string) bool {
	words := strings.Split(strings.ToLower(name), "_")
	for i, w := range words {
		if isSecretWord(w) {
			return true
		}
		if w == "key" && i+1 < len(words) && words[i+1] == "material" {
			return true
		}
	}
	return false
}

// Registry is the in-memory set of screens. It is built at host start from the
// Register calls of the modules and never persisted (UIA-04).
type Registry struct {
	mu      sync.RWMutex
	screens map[string]*Screen
}

// NewRegistry returns an empty registry.
func NewRegistry() *Registry { return &Registry{screens: map[string]*Screen{}} }

// RegisterModule registers every screen of one module or none: a screen that
// fails the rules leaves the module's whole registry unstarted (fail closed,
// UIA-05), and the error says which rule, never a value.
func (r *Registry) RegisterModule(module string, screens []Screen) error {
	prepared := make([]Screen, 0, len(screens))
	for i := range screens {
		sc := screens[i]
		if err := prepare(module, &sc); err != nil {
			return err
		}
		prepared = append(prepared, sc)
	}
	r.mu.Lock()
	defer r.mu.Unlock()
	ids := map[string]bool{}
	for i := range prepared {
		id := prepared[i].ID
		if _, dup := r.screens[id]; dup || ids[id] {
			return invalidRegistration("duplicate screen id " + id)
		}
		ids[id] = true
	}
	for i := range prepared {
		sc := prepared[i]
		r.screens[sc.ID] = &sc
	}
	return nil
}

// Lookup returns the screen with exactly this id; there is no soft matching.
func (r *Registry) Lookup(id string) (*Screen, bool) {
	r.mu.RLock()
	defer r.mu.RUnlock()
	sc, ok := r.screens[id]
	return sc, ok
}

// Screens returns the screens sorted by id.
func (r *Registry) Screens() []*Screen {
	r.mu.RLock()
	defer r.mu.RUnlock()
	out := make([]*Screen, 0, len(r.screens))
	for _, sc := range r.screens {
		out = append(out, sc)
	}
	slices.SortFunc(out, func(a, b *Screen) int { return strings.Compare(a.ID, b.ID) })
	return out
}

func invalidRegistration(detail string) error {
	return errcode.New(errcode.Internal, fmt.Sprintf("%s: %s", registrationMessage, detail))
}

func validIDPart(s string) bool {
	if s == "" {
		return false
	}
	for _, c := range s {
		if (c < 'a' || c > 'z') && (c < '0' || c > '9') && c != '_' {
			return false
		}
	}
	return true
}

// prepare checks one screen against the registration rules and fills defaults.
func prepare(module string, sc *Screen) error {
	if !validIDPart(module) || sc.Module != module {
		return invalidRegistration("screen " + sc.ID + " is not owned by module " + module)
	}
	mod, name, ok := strings.Cut(sc.ID, ".")
	if !ok || mod != module || !validIDPart(name) {
		return invalidRegistration("screen id " + sc.ID + " must be module.screen")
	}
	if err := checkScreenShape(sc); err != nil {
		return err
	}
	fields := slices.Clone(sc.Fields)
	seen := map[string]bool{}
	for i := range fields {
		f := &fields[i]
		if err := prepareField(sc.ID, f); err != nil {
			return err
		}
		if seen[f.Name] {
			return invalidRegistration("screen " + sc.ID + " repeats field " + f.Name)
		}
		seen[f.Name] = true
	}
	sc.Fields = fields
	return nil
}

func checkScreenShape(sc *Screen) error {
	if strings.TrimSpace(sc.Title) == "" || strings.ContainsAny(sc.Title, "\r\n") {
		return invalidRegistration("screen " + sc.ID + " needs a one line title")
	}
	if sc.ItemKind != "" && sc.Item == nil {
		return invalidRegistration("screen " + sc.ID + " has an item kind and no item lookup")
	}
	if len(sc.Fields) > MaxDraftFields {
		return invalidRegistration("screen " + sc.ID + " has too many fields")
	}
	return nil
}

func prepareField(screen string, f *Field) error {
	if !validIDPart(f.Name) {
		return invalidRegistration("screen " + screen + " has a field name that is not lower snake case")
	}
	if IsSecretName(f.Name) {
		return invalidRegistration("screen " + screen + " registers the secret-looking field " + f.Name)
	}
	switch f.Type {
	case TypeText, TypePath, TypeInt, TypeBool:
	case TypeEnum:
		if len(f.Enum) == 0 {
			return invalidRegistration("field " + f.Name + " of " + screen + " has no values")
		}
	case TypeRef:
		if f.Resolve == nil {
			return invalidRegistration("ref field " + f.Name + " of " + screen + " has no resolver")
		}
	default:
		return invalidRegistration("field " + f.Name + " of " + screen + " has an unsupported type")
	}
	if f.MaxBytes < 0 || f.MaxBytes > MaxDraftBytes {
		return invalidRegistration("field " + f.Name + " of " + screen + " has an invalid max_bytes")
	}
	if f.MaxBytes == 0 {
		f.MaxBytes = DefaultFieldBytes
	}
	return nil
}
