package apiclient

import (
	"github.com/syurodev/fugue/internal/platform/redact"
)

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

func substituteKV(list []KeyValue, lookup func(string) (string, error)) ([]KeyValue, error) {
	if len(list) == 0 {
		return nil, nil
	}
	out := make([]KeyValue, len(list))
	for i, kv := range list {
		if !kv.IsEnabled() {
			out[i] = kv
			continue
		}
		val, err := substitute(kv.Value, lookup)
		if err != nil {
			return nil, err
		}
		out[i] = KeyValue{Key: kv.Key, Value: val, Enabled: kv.Enabled}
	}
	return out, nil
}

func substituteSecretKV(list []KeyValue, lookup func(string) (string, error)) ([]SecretKeyValue, error) {
	if len(list) == 0 {
		return nil, nil
	}
	out := make([]SecretKeyValue, len(list))
	for i, kv := range list {
		if !kv.IsEnabled() {
			out[i] = SecretKeyValue{Key: kv.Key, Value: redact.NewSecret(kv.Value), Enabled: false}
			continue
		}
		val, err := substitute(kv.Value, lookup)
		if err != nil {
			return nil, err
		}
		out[i] = SecretKeyValue{Key: kv.Key, Value: redact.NewSecret(val), Enabled: true}
	}
	return out, nil
}

func substituteBody(b *Body, lookup func(string) (string, error)) (*Body, error) {
	out := *b
	var err error
	if b.Text != "" {
		out.Text, err = substitute(b.Text, lookup)
		if err != nil {
			return nil, err
		}
	}
	if len(b.Form) > 0 {
		out.Form, err = substituteKV(b.Form, lookup)
		if err != nil {
			return nil, err
		}
	}
	if len(b.Multipart) > 0 {
		out.Multipart, err = substituteMultipart(b.Multipart, lookup)
		if err != nil {
			return nil, err
		}
	}
	return &out, nil
}

func substituteMultipart(parts []MultipartPart, lookup func(string) (string, error)) ([]MultipartPart, error) {
	out := make([]MultipartPart, len(parts))
	for i, p := range parts {
		if !p.IsEnabled() || p.FilePath != "" {
			out[i] = p
			continue
		}
		val, err := substitute(p.Value, lookup)
		if err != nil {
			return nil, err
		}
		p.Value = val
		out[i] = p
	}
	return out, nil
}

func substituteAuth(a *Auth, lookup func(string) (string, error)) (*Auth, error) {
	out := *a
	var err error
	if out.Username != "" {
		out.Username, err = substitute(out.Username, lookup)
		if err != nil {
			return nil, err
		}
	}
	if out.Password != "" {
		out.Password, err = substitute(out.Password, lookup)
		if err != nil {
			return nil, err
		}
	}
	if out.Token != "" {
		out.Token, err = substitute(out.Token, lookup)
		if err != nil {
			return nil, err
		}
	}
	if out.APIKeyValue != "" {
		out.APIKeyValue, err = substitute(out.APIKeyValue, lookup)
		if err != nil {
			return nil, err
		}
	}
	return &out, nil
}

func substituteSecretAuth(a *Auth, lookup func(string) (string, error)) (*SecretAuth, error) {
	out := &SecretAuth{
		Type:       a.Type,
		APIKeyName: a.APIKeyName,
		APIKeyIn:   a.APIKeyIn,
	}
	var err error
	if a.Username != "" {
		out.Username, err = substitute(a.Username, lookup)
		if err != nil {
			return nil, err
		}
	}
	if a.Password != "" {
		pw, serr := substitute(a.Password, lookup)
		if serr != nil {
			return nil, serr
		}
		out.Password = redact.NewSecret(pw)
	}
	if a.Token != "" {
		tok, serr := substitute(a.Token, lookup)
		if serr != nil {
			return nil, serr
		}
		out.Token = redact.NewSecret(tok)
	}
	if a.APIKeyValue != "" {
		val, serr := substitute(a.APIKeyValue, lookup)
		if serr != nil {
			return nil, serr
		}
		out.APIKeyValue = redact.NewSecret(val)
	}
	return out, nil
}
