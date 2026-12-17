import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { ApiAuthSchema, ApiBodySchema, ApiHttpTargetSchema, ApiRequestSchema } from "../../gen/fugue/apiclient/v1/apiclient_pb";
import { draftFromRequest, requestFromDraft } from "./apiRequestMappers";

const request = (auth: { type: string; token?: string; password?: string }, body: { kind: string; text?: string }) =>
  create(ApiRequestSchema, {
    schema: 1,
    id: "11111111-2222-3333-4444-555555555555",
    name: "r",
    protocol: "http",
    auth: create(ApiAuthSchema, auth),
    target: { case: "http", value: create(ApiHttpTargetSchema, { method: "GET", url: "{{base_url}}", body: create(ApiBodySchema, body) }) },
  });

describe("request draft round trip", () => {
  it("writes back a GraphQL body and an unknown auth type exactly as the file had them", () => {
    const read = request({ type: "ntlm", token: "{{x}}" }, { kind: "graphql" });
    const draft = draftFromRequest(read);
    expect(draft.body).toMatchObject({ kind: "unsupported", rawKind: "graphql" });
    expect(draft.auth).toMatchObject({ type: "unsupported", rawType: "ntlm" });
    const written = requestFromDraft(draft);
    expect(written.auth?.type).toBe("ntlm");
    expect(written.auth?.token).toBe("{{x}}");
    expect(written.target.case === "http" ? written.target.value.body?.kind : "").toBe("graphql");
  });

  it("writes only the fields of the chosen auth type and the body of the chosen kind", () => {
    const draft = draftFromRequest(request({ type: "bearer", token: "{{t}}", password: "{{leftover}}" }, { kind: "json", text: "{}" }));
    const written = requestFromDraft({ ...draft, auth: { ...draft.auth, type: "basic", username: "u", password: "{{p}}" } });
    expect(written.auth).toMatchObject({ type: "basic", username: "u", password: "{{p}}", token: "" });
  });
});
