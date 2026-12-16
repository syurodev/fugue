package apiclient

import (
	"github.com/syurodev/fugue/internal/platform/redact"
)

// SecretMultipartPart is a resolved multipart part whose text value may hold a
// secret. File parts read bytes through WorkspaceFilePort.
type SecretMultipartPart struct {
	Name        string
	Value       redact.Secret
	FilePath    string
	ContentType string
	Enabled     bool
}

func httpTargetOf(req *Request) (HTTPTarget, bool) {
	switch t := req.Target.(type) {
	case HTTPTarget:
		return t, true
	case *HTTPTarget:
		if t != nil {
			return *t, true
		}
		return HTTPTarget{}, true
	case nil:
		return HTTPTarget{}, req.Protocol == ProtocolHTTP
	default:
		return HTTPTarget{}, false
	}
}

func substituteKV(list []KeyValue, subst func(string) (string, error)) ([]KeyValue, error) {
	if len(list) == 0 {
		return nil, nil
	}
	out := make([]KeyValue, len(list))
	for i, kv := range list {
		if !kv.IsEnabled() {
			out[i] = kv
			continue
		}
		val, err := subst(kv.Value)
		if err != nil {
			return nil, err
		}
		out[i] = KeyValue{Key: kv.Key, Value: val, Enabled: kv.Enabled}
	}
	return out, nil
}

func substituteSecretKV(list []KeyValue, subst func(string) (string, error)) ([]SecretKeyValue, error) {
	if len(list) == 0 {
		return nil, nil
	}
	out := make([]SecretKeyValue, len(list))
	for i, kv := range list {
		if !kv.IsEnabled() {
			out[i] = SecretKeyValue{Key: kv.Key, Value: redact.NewSecret(kv.Value), Enabled: false}
			continue
		}
		val, err := subst(kv.Value)
		if err != nil {
			return nil, err
		}
		out[i] = SecretKeyValue{Key: kv.Key, Value: redact.NewSecret(val), Enabled: true}
	}
	return out, nil
}

func substituteBody(b *Body, subst func(string) (string, error)) (*Body, error) {
	out := *b
	var err error
	if b.Text != "" {
		out.Text, err = subst(b.Text)
		if err != nil {
			return nil, err
		}
	}
	if len(b.Form) > 0 {
		out.Form, err = substituteKV(b.Form, subst)
		if err != nil {
			return nil, err
		}
	}
	if len(b.Multipart) > 0 {
		out.Multipart, err = substituteMultipart(b.Multipart, subst)
		if err != nil {
			return nil, err
		}
	}
	return &out, nil
}

func substituteMultipart(parts []MultipartPart, subst func(string) (string, error)) ([]MultipartPart, error) {
	out := make([]MultipartPart, len(parts))
	for i, p := range parts {
		if !p.IsEnabled() || p.FilePath != "" {
			out[i] = p
			continue
		}
		val, err := subst(p.Value)
		if err != nil {
			return nil, err
		}
		p.Value = val
		out[i] = p
	}
	return out, nil
}

func substituteSecretMultipart(parts []MultipartPart, subst func(string) (string, error)) ([]SecretMultipartPart, error) {
	out := make([]SecretMultipartPart, len(parts))
	for i, p := range parts {
		if !p.IsEnabled() || p.FilePath != "" {
			out[i] = SecretMultipartPart{
				Name:        p.Name,
				Value:       redact.NewSecret(p.Value),
				FilePath:    p.FilePath,
				ContentType: p.ContentType,
				Enabled:     p.IsEnabled(),
			}
			continue
		}
		val, err := subst(p.Value)
		if err != nil {
			return nil, err
		}
		out[i] = SecretMultipartPart{
			Name:        p.Name,
			Value:       redact.NewSecret(val),
			ContentType: p.ContentType,
			Enabled:     true,
		}
	}
	return out, nil
}

func substituteAuth(a *Auth, subst func(string) (string, error)) (*Auth, error) {
	out := *a
	var err error
	if out.Username != "" {
		out.Username, err = subst(out.Username)
		if err != nil {
			return nil, err
		}
	}
	if out.Password != "" {
		out.Password, err = subst(out.Password)
		if err != nil {
			return nil, err
		}
	}
	if out.Token != "" {
		out.Token, err = subst(out.Token)
		if err != nil {
			return nil, err
		}
	}
	if out.APIKeyValue != "" {
		out.APIKeyValue, err = subst(out.APIKeyValue)
		if err != nil {
			return nil, err
		}
	}
	return &out, nil
}

func substituteSecretAuth(a *Auth, subst func(string) (string, error)) (*SecretAuth, error) {
	out := &SecretAuth{
		Type:       a.Type,
		APIKeyName: a.APIKeyName,
		APIKeyIn:   a.APIKeyIn,
	}
	var err error
	if a.Username != "" {
		out.Username, err = subst(a.Username)
		if err != nil {
			return nil, err
		}
	}
	if a.Password != "" {
		pw, serr := subst(a.Password)
		if serr != nil {
			return nil, serr
		}
		out.Password = redact.NewSecret(pw)
	}
	if a.Token != "" {
		tok, serr := subst(a.Token)
		if serr != nil {
			return nil, serr
		}
		out.Token = redact.NewSecret(tok)
	}
	if a.APIKeyValue != "" {
		val, serr := subst(a.APIKeyValue)
		if serr != nil {
			return nil, serr
		}
		out.APIKeyValue = redact.NewSecret(val)
	}
	return out, nil
}
