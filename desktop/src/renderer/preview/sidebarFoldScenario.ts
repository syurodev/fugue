// One workspace with many sessions (`?app-host=1&scenario=fold`, FUG-216): 3 open, 25 closed, one of them closed by
// `vendor_exit`. Ages count back from the page load, so a row reads `ready · 2h` or `closed · 3d` on any day.

import { create } from "@bufbuild/protobuf";
import { Vendor, type VendorSession, VendorSessionSchema } from "../../gen/fugue/vendors/v1/vendors_pb";

const HOUR = 3_600_000;
const iso = (agoMs: number) => new Date(Date.now() - agoMs).toISOString();

const ROOTS = ["desktop", "core", "docs", "proto", "tools", "e2e", "kit", "host"];

const base = { workspaceId: "ws1", effort: "medium", permissionMode: "auto", availablePermissionModes: [] as string[] };

export const FOLD_ERROR_SESSION_ID = "closed-error";

export function foldSessions(): VendorSession[] {
  const open = [
    { ...base, sessionId: "open-running", vendor: Vendor.CLAUDE, state: "running", model: "claude-sonnet-4-6", rootName: "desktop", updatedAt: iso(HOUR / 60) },
    { ...base, sessionId: "open-ready", vendor: Vendor.CODEX, state: "ready", model: "gpt-5.2-codex", rootName: "core", updatedAt: iso(2 * HOUR) },
    {
      ...base,
      sessionId: "open-waiting",
      vendor: Vendor.CLAUDE,
      state: "waiting",
      waitingReason: "quota",
      model: "claude-sonnet-4-6",
      rootName: "docs",
      updatedAt: iso(5 * HOUR),
    },
  ];
  const closed = Array.from({ length: 25 }, (_, i) => ({
    ...base,
    sessionId: i === 4 ? FOLD_ERROR_SESSION_ID : `closed-${i}`,
    vendor: i % 3 === 0 ? Vendor.CODEX : Vendor.CLAUDE,
    state: "closed",
    model: "claude-sonnet-4-6",
    rootName: ROOTS[i % ROOTS.length],
    closeReason: i === 4 ? "vendor_exit" : i % 2 === 0 ? "user_request" : "host_stop",
    resumable: i !== 4,
    updatedAt: iso((26 + i * 7) * HOUR),
  }));
  return [...open, ...closed].map((s) => create(VendorSessionSchema, s));
}
