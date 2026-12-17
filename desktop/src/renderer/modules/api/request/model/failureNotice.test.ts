import { describe, expect, it } from "vitest";
import { type ApiEnvironmentVM, ApiFailure, type ApiRequestDraftVM } from "../../../../data";
import { noticeFor } from "./failureNotice";
import { indexOf } from "./variables";

const ENV: ApiEnvironmentVM = {
  name: "dev",
  label: "dev",
  color: "",
  origins: [],
  warnBeforeProdWrites: true,
  version: "v1",
  variables: [
    { name: "base_url", secret: false, value: "https://x", secretRef: "", secretScope: "global" },
    { name: "api_token", secret: true, value: "", secretRef: "tok", secretScope: "global" },
  ],
};
const draft = {
  url: "{{base_url}}/{{id}}",
  query: [],
  headers: [],
  auth: { type: "bearer", token: "{{api_token}}" },
  body: { kind: "none" },
} as unknown as ApiRequestDraftVM;

describe("what the screen says about a refused send", () => {
  const index = indexOf(ENV);

  it("names the undefined variables and points at the environment editor", () => {
    expect(noticeFor(new ApiFailure("missing_variable"), draft, index)).toMatchObject({ names: ["id"], fix: "environment" });
  });

  it("names the secret variables when the vault is locked, and points at the vault", () => {
    expect(noticeFor(new ApiFailure("vault_locked"), draft, index)).toMatchObject({ names: ["api_token"], fix: "vault" });
  });

  it("points at the approval for a secret that was not approved", () => {
    expect(noticeFor(new ApiFailure("secret_binding_unapproved"), draft, index)).toMatchObject({ names: ["api_token"], fix: "approve" });
  });

  it("says no environment is chosen when none is", () => {
    expect(noticeFor(new ApiFailure("missing_variable"), draft, indexOf(undefined)).message).toContain("no environment is chosen");
  });

  it("uses the host-free text of the failure kind for the rest and has nowhere to go", () => {
    expect(noticeFor(new ApiFailure("network", "apiclient.dns_failed"), draft, index)).toEqual({
      message: "The name of the server could not be resolved.",
      names: [],
      fix: "none",
    });
  });
});
