import { create } from "@bufbuild/protobuf";
import { Code, ConnectError, createClient, createRouterTransport } from "@connectrpc/connect";
import { describe, expect, it } from "vitest";
import { ApiClientService, ApiEnvVariableSchema, type SaveEnvironmentRequest, SaveEnvironmentResponseSchema } from "../../gen/fugue/apiclient/v1/apiclient_pb";
import { createApiClientActions, variableFromProto } from "./apiClientActions";
import { ApiFailure, apiFailureText, classifyApiError } from "./apiClientTypes";

function actionsWith(handlers: Parameters<typeof createRouterTransport>[0]) {
  return createApiClientActions(createClient(ApiClientService, createRouterTransport(handlers)));
}

describe("apiClientActions", () => {
  it("sends a secret variable with its secret name and no value, and a plain one with its value", async () => {
    let seen: SaveEnvironmentRequest | undefined;
    const actions = actionsWith(({ service }) => {
      service(ApiClientService, {
        saveEnvironment(req) {
          seen = req;
          return create(SaveEnvironmentResponseSchema, {
            record: { name: req.name, environment: req.environment, stamp: { version: "v2" } },
          });
        },
      });
    });
    const saved = await actions.saveEnvironment("ws", "main", {
      name: "prod",
      version: "v1",
      label: "prod",
      color: "#ff0000",
      origins: ["https://api.example.internal"],
      warnBeforeProdWrites: true,
      variables: [
        { name: "base_url", secret: false, value: "https://api.example.internal", secretRef: "", secretScope: "global" },
        { name: "api_token", secret: true, value: "must-not-leave", secretRef: "prod-api-token", secretScope: "workspace" },
      ],
    });
    const vars = seen?.environment?.variables ?? [];
    expect(seen?.baseVersion).toBe("v1");
    expect(vars[0]?.value).toBe("https://api.example.internal");
    expect(vars[1]?.value).toBe("");
    expect(vars[1]?.secretRef).toBe("prod-api-token");
    expect(saved.variables[1]).toMatchObject({ secret: true, value: "", secretRef: "prod-api-token", secretScope: "workspace" });
    expect(saved.version).toBe("v2");
  });

  it("maps a stale write to a conflict failure", async () => {
    const actions = actionsWith(({ service }) => {
      service(ApiClientService, {
        deleteRequest() {
          throw new ConnectError("stale", Code.Aborted);
        },
      });
    });
    await expect(
      actions.remove("ws", "main", { path: ".fugue/api/a.request.yaml", id: "r1", name: "a", protocol: "http", method: "GET", version: "v1" }),
    ).rejects.toMatchObject({ kind: "conflict" });
  });
});

describe("variableFromProto", () => {
  it("drops a value a secret variable arrives with, and keeps the secret's name and scope", () => {
    const secret = variableFromProto(
      create(ApiEnvVariableSchema, { name: "api_token", secret: true, value: "hunter2-SENTINEL", secretRef: "prod-api-token", secretScope: "workspace" }),
    );
    expect(secret).toEqual({ name: "api_token", secret: true, value: "", secretRef: "prod-api-token", secretScope: "workspace" });
    expect(JSON.stringify(secret)).not.toContain("hunter2");
    const plain = variableFromProto(create(ApiEnvVariableSchema, { name: "base_url", secret: false, value: "https://x", secretRef: "ignored" }));
    expect(plain).toMatchObject({ value: "https://x", secretRef: "" });
  });
});

describe("classifyApiError", () => {
  it("maps transport codes to failure kinds and never shows the host message", () => {
    expect(classifyApiError(new ConnectError("x", Code.NotFound)).kind).toBe("not_found");
    expect(classifyApiError(new ConnectError("x", Code.InvalidArgument)).kind).toBe("invalid");
    expect(classifyApiError(new ConnectError("x", Code.Unavailable)).kind).toBe("unavailable");
    expect(classifyApiError(new Error("boom")).kind).toBe("failed");
    const failure = new ApiFailure("conflict", undefined);
    expect(classifyApiError(failure)).toBe(failure);
    expect(apiFailureText(classifyApiError(new ConnectError("secret detail", Code.Aborted)))).not.toContain("secret detail");
  });
});
