package hostapi

import (
	"github.com/syurodev/fugue/internal/app"
	apiclientv1 "github.com/syurodev/fugue/pkg/pb/fugue/apiclient/v1"
)

func protoAPIStamp(s app.APIFileStamp) *apiclientv1.ApiFileStamp {
	return &apiclientv1.ApiFileStamp{Version: s.Version, Size: s.Size, MtimeNs: s.MtimeNS}
}

func protoAPIIssues(issues []app.APIFileIssue) []*apiclientv1.ApiFileIssue {
	out := make([]*apiclientv1.ApiFileIssue, 0, len(issues))
	for _, iss := range issues {
		out = append(out, &apiclientv1.ApiFileIssue{
			Path:    iss.Path,
			Line:    safeInt32(iss.Line),
			Code:    string(iss.Code),
			Message: iss.Message,
		})
	}
	return out
}

func protoAPIKVs(list []app.APIKeyValue) []*apiclientv1.ApiKeyValue {
	if len(list) == 0 {
		return nil
	}
	out := make([]*apiclientv1.ApiKeyValue, len(list))
	for i, kv := range list {
		out[i] = &apiclientv1.ApiKeyValue{Key: kv.Key, Value: kv.Value, Enabled: kv.Enabled}
	}
	return out
}

func apiKVsFromProto(list []*apiclientv1.ApiKeyValue) []app.APIKeyValue {
	if len(list) == 0 {
		return nil
	}
	out := make([]app.APIKeyValue, len(list))
	for i, kv := range list {
		out[i] = app.APIKeyValue{Key: kv.GetKey(), Value: kv.GetValue(), Enabled: kv.Enabled}
	}
	return out
}

func protoAPIVars(list []app.APIVariable) []*apiclientv1.ApiVariable {
	if len(list) == 0 {
		return nil
	}
	out := make([]*apiclientv1.ApiVariable, len(list))
	for i, v := range list {
		out[i] = &apiclientv1.ApiVariable{Name: v.Name, Value: v.Value}
	}
	return out
}

func apiVarsFromProto(list []*apiclientv1.ApiVariable) []app.APIVariable {
	if len(list) == 0 {
		return nil
	}
	out := make([]app.APIVariable, len(list))
	for i, v := range list {
		out[i] = app.APIVariable{Name: v.GetName(), Value: v.GetValue()}
	}
	return out
}

func protoAPIAuth(a *app.APIAuth) *apiclientv1.ApiAuth {
	if a == nil {
		return nil
	}
	return &apiclientv1.ApiAuth{
		Type:        a.Type,
		Username:    a.Username,
		Password:    a.Password,
		Token:       a.Token,
		ApiKeyName:  a.APIKeyName,
		ApiKeyValue: a.APIKeyValue,
		ApiKeyIn:    a.APIKeyIn,
	}
}

func apiAuthFromProto(a *apiclientv1.ApiAuth) *app.APIAuth {
	if a == nil {
		return nil
	}
	return &app.APIAuth{
		Type:        a.GetType(),
		Username:    a.GetUsername(),
		Password:    a.GetPassword(),
		Token:       a.GetToken(),
		APIKeyName:  a.GetApiKeyName(),
		APIKeyValue: a.GetApiKeyValue(),
		APIKeyIn:    a.GetApiKeyIn(),
	}
}

func protoAPIBody(b *app.APIBody) *apiclientv1.ApiBody {
	if b == nil {
		return nil
	}
	out := &apiclientv1.ApiBody{
		Kind:     b.Kind,
		Text:     b.Text,
		BodyFile: b.BodyFile,
		Form:     protoAPIKVs(b.Form),
		FilePath: b.FilePath,
	}
	if len(b.Multipart) > 0 {
		out.Multipart = make([]*apiclientv1.ApiMultipartPart, len(b.Multipart))
		for i, p := range b.Multipart {
			out.Multipart[i] = &apiclientv1.ApiMultipartPart{
				Name:        p.Name,
				Value:       p.Value,
				FilePath:    p.FilePath,
				ContentType: p.ContentType,
				Enabled:     p.Enabled,
			}
		}
	}
	if b.GraphQL != nil {
		out.Graphql = &apiclientv1.ApiGraphQLBody{Query: b.GraphQL.Query, Variables: b.GraphQL.Variables}
	}
	return out
}

func apiBodyFromProto(b *apiclientv1.ApiBody) *app.APIBody {
	if b == nil {
		return nil
	}
	out := &app.APIBody{
		Kind:     b.GetKind(),
		Text:     b.GetText(),
		BodyFile: b.GetBodyFile(),
		Form:     apiKVsFromProto(b.GetForm()),
		FilePath: b.GetFilePath(),
	}
	if len(b.GetMultipart()) > 0 {
		out.Multipart = make([]app.APIMultipartPart, len(b.GetMultipart()))
		for i, p := range b.GetMultipart() {
			out.Multipart[i] = app.APIMultipartPart{
				Name:        p.GetName(),
				Value:       p.GetValue(),
				FilePath:    p.GetFilePath(),
				ContentType: p.GetContentType(),
				Enabled:     p.Enabled,
			}
		}
	}
	if g := b.GetGraphql(); g != nil {
		out.GraphQL = &app.APIGraphQLBody{Query: g.GetQuery(), Variables: g.GetVariables()}
	}
	return out
}

func protoAPIFolder(f *app.APIFolder) *apiclientv1.ApiFolder {
	if f == nil {
		return nil
	}
	return &apiclientv1.ApiFolder{
		Schema:    safeInt32(f.Schema),
		Name:      f.Name,
		Variables: protoAPIVars(f.Variables),
		Auth:      protoAPIAuth(f.Auth),
		Headers:   protoAPIKVs(f.Headers),
	}
}

func protoAPIRequestRecord(rec *app.APIRequestRecord) *apiclientv1.ApiRequestRecord {
	return &apiclientv1.ApiRequestRecord{
		Path:    rec.Path,
		Stamp:   protoAPIStamp(rec.Stamp),
		Request: protoAPIRequest(&rec.Request),
	}
}

func protoAPIRequest(r *app.APIRequest) *apiclientv1.ApiRequest {
	if r == nil {
		return nil
	}
	pr := &apiclientv1.ApiRequest{
		Schema:      safeInt32(r.Schema),
		Id:          r.ID,
		Name:        r.Name,
		Description: r.Description,
		Protocol:    r.Protocol,
		Auth:        protoAPIAuth(r.Auth),
		Variables:   protoAPIVars(r.Variables),
	}
	if len(r.Extract) > 0 {
		pr.Extract = make([]*apiclientv1.ApiExtractRule, len(r.Extract))
		for i, e := range r.Extract {
			pr.Extract[i] = &apiclientv1.ApiExtractRule{Name: e.Name, Source: e.Source, Expression: e.Expression, Secret: e.Secret}
		}
	}
	if len(r.Assert) > 0 {
		pr.Assert = make([]*apiclientv1.ApiAssertRule, len(r.Assert))
		for i, a := range r.Assert {
			pr.Assert[i] = &apiclientv1.ApiAssertRule{Source: a.Source, Expression: a.Expression, Operator: a.Operator, Expected: a.Expected}
		}
	}
	var ht *app.APIHTTPTarget
	switch v := r.Target.(type) {
	case app.APIHTTPTarget:
		ht = &v
	case *app.APIHTTPTarget:
		ht = v
	}
	if ht != nil {
		pt := &apiclientv1.ApiHttpTarget{
			Method:  ht.Method,
			Url:     ht.URL,
			Query:   protoAPIKVs(ht.Query),
			Headers: protoAPIKVs(ht.Headers),
			Body:    protoAPIBody(ht.Body),
		}
		if ht.Settings != nil {
			pt.Settings = &apiclientv1.ApiHttpSettings{
				TimeoutSeconds:  safeInt32(ht.Settings.TimeoutSeconds),
				FollowRedirects: ht.Settings.FollowRedirects,
				VerifyTls:       ht.Settings.VerifyTLS,
			}
		}
		pr.Target = &apiclientv1.ApiRequest_Http{Http: pt}
	}
	return pr
}

func apiRequestFromProto(pr *apiclientv1.ApiRequest) app.APIRequest {
	if pr == nil {
		return app.APIRequest{}
	}
	r := app.APIRequest{
		Schema:      int(pr.GetSchema()),
		ID:          pr.GetId(),
		Name:        pr.GetName(),
		Description: pr.GetDescription(),
		Protocol:    pr.GetProtocol(),
		Auth:        apiAuthFromProto(pr.GetAuth()),
		Variables:   apiVarsFromProto(pr.GetVariables()),
	}
	if len(pr.GetExtract()) > 0 {
		r.Extract = make([]app.APIExtractRule, len(pr.GetExtract()))
		for i, e := range pr.GetExtract() {
			r.Extract[i] = app.APIExtractRule{Name: e.GetName(), Source: e.GetSource(), Expression: e.GetExpression(), Secret: e.GetSecret()}
		}
	}
	if len(pr.GetAssert()) > 0 {
		r.Assert = make([]app.APIAssertRule, len(pr.GetAssert()))
		for i, a := range pr.GetAssert() {
			r.Assert[i] = app.APIAssertRule{Source: a.GetSource(), Expression: a.GetExpression(), Operator: a.GetOperator(), Expected: a.GetExpected()}
		}
	}
	if pt := pr.GetHttp(); pt != nil {
		ht := app.APIHTTPTarget{
			Method:  pt.GetMethod(),
			URL:     pt.GetUrl(),
			Query:   apiKVsFromProto(pt.GetQuery()),
			Headers: apiKVsFromProto(pt.GetHeaders()),
			Body:    apiBodyFromProto(pt.GetBody()),
		}
		if s := pt.GetSettings(); s != nil {
			ht.Settings = &app.APIHTTPSettings{
				TimeoutSeconds:  int(s.GetTimeoutSeconds()),
				FollowRedirects: s.FollowRedirects,
				VerifyTLS:       s.VerifyTls,
			}
		}
		r.Target = ht
	}
	return r
}

func protoAPIEnvironmentRecord(rec *app.APIEnvironmentRecord) *apiclientv1.ApiEnvironmentRecord {
	env := &rec.Environment
	vars := make([]*apiclientv1.ApiEnvVariable, len(env.Variables))
	for i, v := range env.Variables {
		val := v.Value
		if v.Secret {
			val = ""
		}
		vars[i] = &apiclientv1.ApiEnvVariable{
			Name:        v.Name,
			Value:       val,
			Secret:      v.Secret,
			SecretRef:   v.SecretRef,
			SecretScope: v.SecretScope,
		}
	}
	return &apiclientv1.ApiEnvironmentRecord{
		Path:  rec.Path,
		Name:  rec.Name,
		Stamp: protoAPIStamp(rec.Stamp),
		Environment: &apiclientv1.ApiEnvironment{
			Schema:               safeInt32(env.Schema),
			Name:                 env.Name,
			EnvLabel:             env.EnvLabel,
			Variables:            vars,
			Origins:              env.Origins,
			WarnBeforeProdWrites: env.WarnBeforeProdWrites,
			Color:                env.Color,
		},
	}
}

func apiEnvironmentFromProto(pe *apiclientv1.ApiEnvironment) app.APIEnvironment {
	if pe == nil {
		return app.APIEnvironment{}
	}
	vars := make([]app.APIEnvVariable, len(pe.GetVariables()))
	for i, v := range pe.GetVariables() {
		vars[i] = app.APIEnvVariable{
			Name:        v.GetName(),
			Value:       v.GetValue(),
			Secret:      v.GetSecret(),
			SecretRef:   v.GetSecretRef(),
			SecretScope: v.GetSecretScope(),
		}
	}
	return app.APIEnvironment{
		Schema:               int(pe.GetSchema()),
		Name:                 pe.GetName(),
		EnvLabel:             pe.GetEnvLabel(),
		Variables:            vars,
		Origins:              pe.GetOrigins(),
		WarnBeforeProdWrites: pe.WarnBeforeProdWrites,
		Color:                pe.GetColor(),
	}
}

func protoAPITimings(t app.APIPhaseTimings) *apiclientv1.ApiPhaseTimings {
	return &apiclientv1.ApiPhaseTimings{
		DnsMs:       t.DNSMs,
		TcpMs:       t.TCPMs,
		TlsMs:       t.TLSMs,
		FirstByteMs: t.FirstByteMs,
		TotalMs:     t.TotalMs,
	}
}

func protoAPIRedirectChain(hops []app.APIRedirectHop) []*apiclientv1.ApiRedirectHop {
	if len(hops) == 0 {
		return nil
	}
	out := make([]*apiclientv1.ApiRedirectHop, len(hops))
	for i, h := range hops {
		out[i] = &apiclientv1.ApiRedirectHop{
			StatusCode: safeInt32(h.StatusCode),
			Url:        h.URL,
			Downgraded: h.Downgraded,
		}
	}
	return out
}

func protoAPIExchangeEvent(ev *app.APIExchangeEvent) *apiclientv1.SendResponse {
	res := &apiclientv1.SendResponse{
		ExchangeId:  ev.ExchangeID,
		Kind:        string(ev.Kind),
		TimestampMs: ev.Timestamp.UnixMilli(),
	}
	populateExchangeEventOneof(res, ev)
	return res
}

func populateExchangeEventOneof(res *apiclientv1.SendResponse, ev *app.APIExchangeEvent) {
	switch {
	case ev.Started != nil:
		res.Event = &apiclientv1.SendResponse_Started{Started: &apiclientv1.ApiStartedEvent{
			Protocol: ev.Started.Protocol, Method: ev.Started.Method, DisplayUrl: ev.Started.DisplayURL,
			EnvName: ev.Started.EnvName, EnvLabel: ev.Started.EnvLabel,
		}}
	case ev.Connected != nil:
		res.Event = &apiclientv1.SendResponse_Connected{Connected: &apiclientv1.ApiConnectedEvent{
			ProtocolUsed: ev.Connected.ProtocolUsed, Timings: protoAPITimings(ev.Connected.Timings),
			InsecureTls: ev.Connected.InsecureTLS, MetadataAddress: ev.Connected.MetadataAddress,
		}}
	case ev.Sent != nil:
		res.Event = &apiclientv1.SendResponse_Sent{Sent: &apiclientv1.ApiSentEvent{
			Method: ev.Sent.Method, Headers: protoAPIKVs(ev.Sent.Headers),
			BytesSent: ev.Sent.BytesSent, ProtocolUsed: ev.Sent.ProtocolUsed,
		}}
	case ev.Received != nil:
		res.Event = &apiclientv1.SendResponse_Received{Received: &apiclientv1.ApiReceivedEvent{
			IsHead: ev.Received.IsHead, StatusCode: safeInt32(ev.Received.StatusCode), StatusText: ev.Received.StatusText,
			Headers: protoAPIKVs(ev.Received.Headers), Chunk: ev.Received.Chunk,
			Truncated: ev.Received.Truncated,
		}}
	case ev.Closed != nil:
		res.Event = &apiclientv1.SendResponse_Closed{Closed: &apiclientv1.ApiClosedEvent{
			StatusCode: safeInt32(ev.Closed.StatusCode), Timings: protoAPITimings(ev.Closed.Timings),
			BytesSent: ev.Closed.BytesSent, BytesReceived: ev.Closed.BytesReceived,
			BodyTruncated: ev.Closed.BodyTruncated, SavedToFile: ev.Closed.SavedToFile,
			SavedPath: ev.Closed.SavedPath, RedirectChain: protoAPIRedirectChain(ev.Closed.RedirectChain),
			InsecureTls: ev.Closed.InsecureTLS, MetadataAddress: ev.Closed.MetadataAddress,
		}}
	case ev.Error != nil:
		res.Event = &apiclientv1.SendResponse_Error{Error: &apiclientv1.ApiErrorEvent{
			Code: string(ev.Error.Code), Phase: ev.Error.Phase, Message: ev.Error.Message,
		}}
	case ev.Warning != nil:
		res.Event = &apiclientv1.SendResponse_Warning{Warning: &apiclientv1.ApiWarningEvent{
			Code: ev.Warning.Code, Message: ev.Warning.Message,
		}}
	case ev.WarningRequired != nil:
		items := make([]*apiclientv1.ApiWarningItem, len(ev.WarningRequired.Warnings))
		for i, w := range ev.WarningRequired.Warnings {
			items[i] = &apiclientv1.ApiWarningItem{Code: w.Code, Message: w.Message, CanDisable: w.CanDisable}
		}
		res.Event = &apiclientv1.SendResponse_WarningRequired{WarningRequired: &apiclientv1.ApiWarningRequiredEvent{
			Method: ev.WarningRequired.Method, DisplayUrl: ev.WarningRequired.DisplayURL,
			EnvName: ev.WarningRequired.EnvName, EnvLabel: ev.WarningRequired.EnvLabel,
			ConfirmationToken: ev.WarningRequired.ConfirmationToken, Warnings: items,
		}}
	}
}

func protoAPISecretBinding(b *app.APISecretBinding) *apiclientv1.ApiSecretBinding {
	var ms int64
	if !b.ApprovedAt.IsZero() {
		ms = b.ApprovedAt.UnixMilli()
	}
	return &apiclientv1.ApiSecretBinding{
		WorkspaceId:     b.WorkspaceID,
		RootName:        b.RootName,
		EnvironmentName: b.EnvironmentName,
		VariableName:    b.VariableName,
		SecretRef:       b.SecretRef,
		SecretScope:     b.SecretScope,
		ApprovedAtMs:    ms,
	}
}
