// The seed of the request editor tests (FUG-352): one request per thing the editor has to handle, and two environments, one of them `prod`
// with a secret variable. The fake host plants a sentinel as the value of every secret variable it lists, so a test can prove nothing shows it.

import type { ApiFakeSeed } from "../preview/apiFakeHost";

const BASE = ".fugue/api";

export const PATHS = {
  get: `${BASE}/users/get-user.request.yaml`,
  secure: `${BASE}/secure.request.yaml`,
  missing: `${BASE}/missing.request.yaml`,
  post: `${BASE}/users/create-user.request.yaml`,
} as const;

export const REQUEST_SEED: ApiFakeSeed = {
  requests: [
    {
      path: PATHS.get,
      name: "Get user",
      method: "GET",
      url: "{{base_url}}/v1/users/{{user_id}}",
      headers: [{ key: "Accept", value: "application/json" }],
    },
    { path: PATHS.secure, name: "Secure", method: "GET", url: "{{base_url}}/secure", auth: { type: "bearer", token: "{{api_token}}" } },
    { path: PATHS.missing, name: "Missing", method: "GET", url: "{{base_url}}/{{nope}}" },
    { path: PATHS.post, name: "Create user", method: "POST", url: "{{base_url}}/v1/users", body: { kind: "json", text: '{"name":"{{user_id}}"}' } },
  ],
  environments: [
    {
      file: "dev",
      schema: 1,
      name: "dev",
      envLabel: "dev",
      color: "#22c55e",
      origins: ["https://dev.example.internal"],
      variables: [
        { name: "base_url", value: "https://dev.example.internal", secret: false },
        { name: "user_id", value: "42", secret: false },
      ],
    },
    {
      file: "prod",
      schema: 1,
      name: "prod",
      envLabel: "prod",
      color: "#ef4444",
      warnBeforeProdWrites: true,
      origins: ["https://api.example.internal"],
      variables: [
        { name: "base_url", value: "https://api.example.internal", secret: false },
        { name: "user_id", value: "7", secret: false },
        { name: "api_token", secret: true, secretRef: "prod-api-token", secretScope: "workspace" },
      ],
    },
  ],
  secrets: [{ name: "prod-api-token", scope: "workspace" }],
  active: "dev",
};
