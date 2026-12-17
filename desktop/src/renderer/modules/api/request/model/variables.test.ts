import { describe, expect, it } from "vitest";
import type { ApiEnvironmentVM, ApiRequestDraftVM } from "../../../../data";
import { describeVariable, indexOf, NO_VARIABLES, receivingHosts, substituteUrl, undefinedVariables, usedSecrets, usedVariables } from "./variables";

const ENV: ApiEnvironmentVM = {
  name: "prod",
  label: "prod",
  color: "",
  origins: [],
  warnBeforeProdWrites: true,
  version: "v1",
  variables: [
    { name: "base_url", secret: false, value: "https://api.example.internal", secretRef: "", secretScope: "global" },
    { name: "api_token", secret: true, value: "should-never-be-here", secretRef: "prod-token", secretScope: "workspace" },
  ],
};

const draft = (patch: Partial<ApiRequestDraftVM>): ApiRequestDraftVM =>
  ({
    name: "r",
    method: "GET",
    url: "",
    query: [],
    headers: [],
    auth: { type: "inherit", rawType: "", username: "", password: "", token: "", apiKeyName: "", apiKeyValue: "", apiKeyIn: "header" },
    body: { kind: "none", rawKind: "", text: "", form: [], multipart: [], filePath: "" },
    timeoutSeconds: 0,
    followRedirects: true,
    verifyTls: true,
    ownVariables: [],
    rest: {} as ApiRequestDraftVM["rest"],
    ...patch,
  }) as ApiRequestDraftVM;

describe("variable index", () => {
  it("never carries a secret's value, whatever the list held", () => {
    const index = indexOf(ENV);
    expect(index.variables.get("api_token")).toEqual({ secret: true, value: "", secretRef: "prod-token", secretScope: "workspace" });
  });

  it("lets a request's own variable win over the environment's", () => {
    const index = indexOf(ENV, [{ name: "base_url", value: "http://local" }]);
    expect(index.variables.get("base_url")?.value).toBe("http://local");
  });

  it("describes a value, a secret by its name only, and an undefined name", () => {
    const index = indexOf(ENV);
    expect(describeVariable(index, "base_url")).toEqual({ tone: "plain", hover: "base_url = https://api.example.internal" });
    expect(describeVariable(index, "api_token")).toEqual({ tone: "secret", hover: "api_token" });
    expect(describeVariable(index, "nope")).toEqual({ tone: "missing", hover: "nope is not defined in prod" });
    expect(describeVariable(NO_VARIABLES, "nope").hover).toBe("nope: no environment is chosen");
  });
});

describe("what a request uses", () => {
  it("counts only what is sent: enabled rows and the fields of the chosen auth type", () => {
    const d = draft({
      url: "{{base_url}}/{{id}}",
      query: [
        { key: "a", value: "{{q}}", enabled: true },
        { key: "b", value: "{{off}}", enabled: false },
      ],
      auth: { type: "bearer", rawType: "", username: "{{ignored}}", password: "", token: "{{api_token}}", apiKeyName: "", apiKeyValue: "", apiKeyIn: "header" },
      body: {
        kind: "json",
        rawKind: "",
        text: '{"x":"{{body_var}}"}',
        form: [{ key: "k", value: "{{form_var}}", enabled: true }],
        multipart: [],
        filePath: "",
      },
    });
    expect(usedVariables(d)).toEqual(["base_url", "id", "q", "api_token", "body_var"]);
  });

  it("finds the undefined names and the secrets, with the secret each points at", () => {
    const d = draft({ url: "{{base_url}}/{{id}}", headers: [{ key: "Authorization", value: "Bearer {{api_token}}", enabled: true }] });
    const index = indexOf(ENV);
    expect(undefinedVariables(d, index)).toEqual(["id"]);
    expect(usedSecrets(d, index)).toEqual([{ name: "api_token", secretRef: "prod-token", secretScope: "workspace" }]);
  });
});

describe("the URL a secret would be sent to", () => {
  const index = indexOf(ENV);

  it("replaces plain variables and leaves a secret as its name", () => {
    expect(substituteUrl("{{base_url}}/v1?t={{api_token}}&x={{nope}}", index)).toBe("https://api.example.internal/v1?t={{api_token}}&x={{nope}}");
  });

  it("names the host of the substituted URL and none for a URL that does not parse", () => {
    expect(receivingHosts("{{base_url}}/v1", index)).toEqual(["api.example.internal"]);
    expect(receivingHosts("{{nope}}/v1", index)).toEqual([]);
    expect(receivingHosts("", index)).toEqual([]);
  });
});
