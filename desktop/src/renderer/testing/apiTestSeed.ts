// The seed the component tests share (FUG-351): a small collection with nested folders, three environments and two stored secrets.
// The URLs hold `{{name}}` placeholders, as stored.

import type { ApiFakeSeed } from "../preview/apiFakeHost";

const BASE = ".fugue/api";

export const TEST_SEED: ApiFakeSeed = {
  requests: [
    { path: `${BASE}/health.request.yaml`, name: "Health check", method: "GET", url: "{{base_url}}/health" },
    { path: `${BASE}/users/get-user.request.yaml`, name: "Get user", method: "GET", url: "{{base_url}}/v1/users/{{user_id}}" },
    { path: `${BASE}/users/create-user.request.yaml`, name: "Create user", method: "POST", url: "https://billing.example.internal/v1/users" },
    { path: `${BASE}/users/update-user.request.yaml`, name: "Update user", method: "PATCH", url: "{{base_url}}/v1/users/{{user_id}}" },
    { path: `${BASE}/users/admin/delete-user.request.yaml`, name: "Delete user", method: "DELETE", url: "{{base_url}}/v1/users/{{user_id}}" },
    { path: `${BASE}/orders/health.request.yaml`, name: "Health check", method: "GET", url: "{{base_url}}/orders/health" },
  ],
  environments: [
    {
      file: "dev",
      schema: 1,
      name: "dev",
      envLabel: "dev",
      color: "#22c55e",
      origins: ["https://dev.example.internal"],
      variables: [{ name: "base_url", value: "https://dev.example.internal", secret: false }],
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
        { name: "api_token", secret: true, secretRef: "prod-api-token", secretScope: "workspace" },
      ],
    },
  ],
  secrets: [
    { name: "prod-api-token", scope: "workspace" },
    { name: "ci-key", scope: "global" },
  ],
  active: "dev",
};
