// The API client module in the app frame on a stateful in-memory host, for the Playwright specs (`?api-preview=1`, FUG-351).
// Scenes: `tree` (the default), `empty`, `error` (the first read of the collection fails, the retry works), `no-root`. A spec reads what
// the screen wrote from `window.__apiPreviewRecorded` and changes the files behind the screen with `window.__apiPreview`.

import { useEffect, useMemo } from "react";
import { applyThemeMode, type ThemeMode } from "../../kit";
import { createHostData, HostDataProvider } from "../data";
import { AppFrame } from "../frame/AppFrame";
import type { FrameData } from "../frame/frameData";
import { SAMPLE_SESSIONS, SAMPLE_WORKSPACES } from "../frame/sampleData";
import { ENV_COLORS } from "../modules/api/model/environment";
import { HostConnectionManager } from "../rpc/hostConnection";
import { type ApiFakeControl, type ApiFakeRecord, type ApiFakeSeed, createApiFakeHost } from "./apiFakeHost";

function envHex(name: string): string {
  return ENV_COLORS.find((c) => c.name === name)?.hex ?? "";
}

type ApiScene = "tree" | "empty" | "error" | "no-root";

function sceneParam(): ApiScene {
  const param = new URLSearchParams(window.location.search).get("scene");
  return param === "empty" || param === "error" || param === "no-root" ? param : "tree";
}

function themeParam(): ThemeMode {
  return new URLSearchParams(window.location.search).get("theme") === "dark" ? "dark" : "light";
}

const BASE = ".fugue/api";

const REQUESTS: ApiFakeSeed["requests"] = [
  { path: `${BASE}/health.request.yaml`, name: "Health check", method: "GET", url: "{{base_url}}/health" },
  { path: `${BASE}/users/list-users.request.yaml`, name: "List users", method: "GET", url: "{{base_url}}/v1/users" },
  { path: `${BASE}/users/get-user.request.yaml`, name: "Get user", method: "GET", url: "{{base_url}}/v1/users/{{user_id}}" },
  {
    path: `${BASE}/users/create-user.request.yaml`,
    name: "Create user",
    method: "POST",
    url: "{{base_url}}/v1/users",
    headers: [
      { key: "Accept", value: "application/json" },
      { key: "X-Request-Source", value: "fugue", enabled: false },
    ],
    auth: { type: "bearer", token: "{{api_token}}" },
    body: { kind: "json", text: '{\n  "name": "Ada",\n  "team": "{{user_id}}"\n}' },
  },
  { path: `${BASE}/users/update-user.request.yaml`, name: "Update user", method: "PATCH", url: "{{base_url}}/v1/users/{{user_id}}" },
  { path: `${BASE}/users/replace-user.request.yaml`, name: "Replace user", method: "PUT", url: "{{base_url}}/v1/users/{{user_id}}" },
  { path: `${BASE}/users/admin/delete-user.request.yaml`, name: "Delete user", method: "DELETE", url: "{{base_url}}/v1/users/{{user_id}}" },
  { path: `${BASE}/orders/list-orders.request.yaml`, name: "List orders", method: "GET", url: "{{base_url}}/v1/orders" },
  {
    path: `${BASE}/orders/create-order.request.yaml`,
    name: "Create order",
    method: "POST",
    url: "{{base_url}}/v1/orders",
    body: { kind: "json", text: '{ "sku": "A-1" }' },
  },
];

function seed(scene: ApiScene): ApiFakeSeed {
  return {
    requests: scene === "empty" ? [] : REQUESTS,
    secrets: [
      { name: "staging-api-token", scope: "global" },
      { name: "prod-api-token", scope: "global" },
      { name: "fugue-ci-key", scope: "workspace" },
    ],
    active: "stg",
    writableRoot: scene !== "no-root",
    environments: [
      {
        file: "dev",
        schema: 1,
        name: "dev",
        envLabel: "dev",
        color: envHex("Green"),
        origins: ["http://localhost:8080"],
        warnBeforeProdWrites: true,
        variables: [
          { name: "base_url", value: "http://localhost:8080", secret: false, secretRef: "", secretScope: "" },
          { name: "user_id", value: "42", secret: false, secretRef: "", secretScope: "" },
        ],
      },
      {
        file: "stg",
        schema: 1,
        name: "stg",
        envLabel: "stg",
        color: envHex("Yellow"),
        origins: ["https://api.staging.example.internal"],
        warnBeforeProdWrites: true,
        variables: [
          { name: "base_url", value: "https://api.staging.example.internal", secret: false, secretRef: "", secretScope: "" },
          { name: "user_id", value: "7", secret: false, secretRef: "", secretScope: "" },
          { name: "api_token", value: "", secret: true, secretRef: "staging-api-token", secretScope: "global" },
        ],
      },
      {
        file: "prod",
        schema: 1,
        name: "prod",
        envLabel: "prod",
        color: envHex("Red"),
        origins: ["https://api.example.internal", "https://auth.example.internal"],
        warnBeforeProdWrites: true,
        variables: [
          { name: "base_url", value: "https://api.example.internal", secret: false, secretRef: "", secretScope: "" },
          { name: "api_token", value: "", secret: true, secretRef: "prod-api-token", secretScope: "global" },
          { name: "ci_key", value: "", secret: true, secretRef: "fugue-ci-key", secretScope: "workspace" },
        ],
      },
      {
        // A label with capitals, a right-to-left override and a zero-width space (no lower-case "prod" for other selectors to match): the warn dialog has to show them as text, not obey them.
        file: "eu-west",
        schema: 1,
        name: "eu-west",
        envLabel: "PROD\u202e\u200b",
        color: envHex("Red"),
        origins: ["https://api.example.internal"],
        warnBeforeProdWrites: true,
        variables: [{ name: "base_url", value: "https://api.example.internal", secret: false, secretRef: "", secretScope: "" }],
      },
    ],
  };
}

export interface ApiPreviewControl extends ApiFakeControl {
  /** The paths of the request files the host holds now. */
  paths(): string[];
}

export function ApiPreview() {
  const theme = themeParam();
  const scene = sceneParam();

  const { hostData, manager } = useMemo(() => {
    const fake = createApiFakeHost(seed(scene));
    if (scene === "error") fake.control.failNextList();
    const w = window as unknown as { __apiPreviewRecorded?: ApiFakeRecord; __apiPreview?: ApiPreviewControl };
    w.__apiPreviewRecorded = fake.record;
    w.__apiPreview = { ...fake.control, paths: fake.paths };
    const mgr = new HostConnectionManager({ transport: fake.transport });
    return { hostData: createHostData({ transport: fake.transport, manager: mgr, agentUiClaim: async () => true }), manager: mgr };
  }, [scene]);

  useEffect(() => {
    manager.start();
    return () => {
      void manager.stop();
    };
  }, [manager]);

  useEffect(() => applyThemeMode(theme), [theme]);

  const frameData = useMemo<FrameData>(() => {
    const pane = { kind: "api" as const, title: "API client", workspaceId: "ws-fugue" };
    return { workspaces: SAMPLE_WORKSPACES, sessions: SAMPLE_SESSIONS, initialPanes: [pane], fillPanes: [pane] };
  }, []);

  return (
    <HostDataProvider data={hostData}>
      <AppFrame initialTheme={theme} platformOverride="linux" initialPreset="1-up" data={frameData} requestedSection={{ section: "api", nonce: 1 }} />
    </HostDataProvider>
  );
}
