import { describe, expect, it } from "vitest";
import type { ApiEnvironmentVM } from "../../../data";
import {
  draftFromEnvironment,
  emptyEnvDraft,
  emptyOrigin,
  emptyVariable,
  hasErrors,
  isDirty,
  isProdLabel,
  labelError,
  originError,
  swatchOf,
  toSaveInput,
  validateDraft,
  withSecret,
} from "./environment";

const saved: ApiEnvironmentVM = {
  name: "prod",
  label: "prod",
  color: "#ef4444",
  variables: [
    { name: "base_url", secret: false, value: "https://api.example.internal", secretRef: "", secretScope: "global" },
    { name: "api_token", secret: true, value: "", secretRef: "prod-api-token", secretScope: "workspace" },
  ],
  origins: ["https://api.example.internal"],
  warnBeforeProdWrites: true,
  version: "v7",
};

describe("environment label", () => {
  it("is required with no default", () => {
    expect(emptyEnvDraft().label).toBe("");
    expect(labelError("")).toBe("Choose an environment label.");
    expect(labelError("   ")).toBe("Choose an environment label.");
  });

  it("takes the host's characters and length, case ignored", () => {
    expect(labelError("Prod")).toBeUndefined();
    expect(labelError("stg-eu.1_a")).toBeUndefined();
    expect(labelError("my env")).toBeDefined();
    expect(labelError("x".repeat(33))).toBeDefined();
    expect(isProdLabel(" PROD ")).toBe(true);
    expect(isProdLabel("production")).toBe(false);
  });
});

describe("validateDraft", () => {
  const filled = { ...emptyEnvDraft(), name: "dev", label: "dev" };

  it("passes a draft with a name and a label", () => {
    expect(hasErrors(validateDraft(filled, true, new Set()))).toBe(false);
  });

  it("blocks save while the label is empty", () => {
    expect(validateDraft({ ...filled, label: "" }, true, new Set()).label).toBeDefined();
  });

  it("checks the file name of a new environment only, and against the other names", () => {
    expect(validateDraft({ ...filled, name: "a/b" }, true, new Set()).name).toBeDefined();
    expect(validateDraft({ ...filled, name: "Dev" }, true, new Set(["dev"])).name).toBeDefined();
    expect(validateDraft({ ...filled, name: "" }, false, new Set()).name).toBeUndefined();
  });

  it("asks for a name per variable, no repeats, and a secret's name for a secret variable", () => {
    const a = { ...emptyVariable(), name: "token" };
    const b = { ...emptyVariable(), name: "token" };
    const c = withSecret({ ...emptyVariable(), name: "key" }, true);
    const errors = validateDraft({ ...filled, variables: [a, b, c, emptyVariable()] }, false, new Set());
    expect(errors.variables[a.key]).toBeUndefined();
    expect(errors.variables[b.key]?.name).toBeDefined();
    expect(errors.variables[c.key]?.secretRef).toBeDefined();
    expect(Object.keys(errors.variables)).toHaveLength(3);
  });

  it("validates each origin as a scheme, host and port with no path", () => {
    expect(originError("https://api.example.internal")).toBeUndefined();
    expect(originError("http://localhost:8080")).toBeUndefined();
    expect(originError("")).toBeDefined();
    expect(originError("ftp://x.y")).toBeDefined();
    expect(originError("https://x.y/v1")).toBeDefined();
    expect(originError("https://x.y/")).toBeDefined();
    expect(originError("https://user:pw@x.y")).toBeDefined();
    expect(originError("api.example.internal")).toBeDefined();
    const bad = emptyOrigin();
    expect(validateDraft({ ...filled, origins: [bad] }, false, new Set()).origins[bad.key]).toBeDefined();
  });
});

describe("secret variables never hold a value", () => {
  it("drops a typed value when the variable becomes secret, and the secret's name when it becomes plain again", () => {
    const typed = { ...emptyVariable(), name: "t", value: "plain-text-value" };
    const secret = withSecret(typed, true);
    expect(secret).toMatchObject({ secret: true, value: "" });
    const named = { ...secret, secretRef: "prod-api-token" };
    expect(withSecret(named, false)).toMatchObject({ secret: false, secretRef: "" });
  });

  it("loads a saved secret with its name and no value, and sends it back the same way", () => {
    const draft = draftFromEnvironment(saved);
    const token = draft.variables.find((v) => v.name === "api_token");
    expect(token).toMatchObject({ secret: true, value: "", secretRef: "prod-api-token", secretScope: "workspace" });
    const sent = toSaveInput(draft, saved.version).variables.find((v) => v.name === "api_token");
    expect(sent).toEqual({ name: "api_token", secret: true, value: "", secretRef: "prod-api-token", secretScope: "workspace" });
  });

  it("sends no value for a secret even if one was forced into the draft", () => {
    const forced = { ...withSecret({ ...emptyVariable(), name: "t" }, true), secretRef: "s", value: "leaked" };
    expect(toSaveInput({ ...emptyEnvDraft(), name: "x", label: "dev", variables: [forced] }, "").variables[0]?.value).toBe("");
  });
});

describe("toSaveInput and isDirty", () => {
  it("normalizes the label and keeps the version", () => {
    const input = toSaveInput({ ...draftFromEnvironment(saved), label: " Prod " }, "v7");
    expect(input).toMatchObject({ name: "prod", label: "prod", version: "v7", warnBeforeProdWrites: true });
  });

  it("is clean when nothing changed and dirty when a field did", () => {
    const draft = draftFromEnvironment(saved);
    expect(isDirty(draft, saved)).toBe(false);
    expect(isDirty({ ...draft, warnBeforeProdWrites: false }, saved)).toBe(true);
    expect(isDirty(emptyEnvDraft(), undefined)).toBe(false);
  });

  it("names the swatch of a stored color and none for another", () => {
    expect(swatchOf("#ef4444")).toBe("bg-palette-red");
    expect(swatchOf("#123456")).toBeUndefined();
    expect(swatchOf("")).toBeUndefined();
  });
});
