// Wire-to-VM mapping for fugue.accounts.v1 protobufs and the `quota` / `login`
// topic JSON payloads. Generated protobuf types stay behind this file.

import type { Account, QuotaWindow } from "../../gen/fugue/accounts/v1/accounts_pb";
import { Vendor } from "../../gen/fugue/vendors/v1/vendors_pb";
import { type AccountVM, type LoginProgressVM, type QuotaWindowVM, sanitizeQuotaGate } from "./accountsModel";

export function vendorStringFromProto(vendor: Vendor): string {
  switch (vendor) {
    case Vendor.CLAUDE:
      return "claude";
    case Vendor.CODEX:
      return "codex";
    case Vendor.AGY:
      return "agy";
    default:
      return "";
  }
}

export function vendorProtoFromString(vendor: string): Vendor {
  switch (vendor) {
    case "claude":
      return Vendor.CLAUDE;
    case "codex":
      return Vendor.CODEX;
    case "agy":
      return Vendor.AGY;
    default:
      return Vendor.UNSPECIFIED;
  }
}

function windowFromProto(w: QuotaWindow): QuotaWindowVM {
  return {
    name: w.name,
    utilization: Number.isFinite(w.utilization) ? w.utilization : 0,
    resetsAt: w.resetsAt,
    status: w.status,
    group: w.group,
    label: w.label,
  };
}

export function accountFromProto(a: Account): AccountVM {
  return {
    vendor: vendorStringFromProto(a.vendor),
    state: a.state,
    pausedUntil: a.pausedUntil,
    login: a.login,
    quotaKnown: a.quotaKnown,
    quotaGate: sanitizeQuotaGate(a.quotaGate),
    windows: a.windows.map(windowFromProto),
    updatedAt: a.updatedAt,
    cli: a.cli,
    checkedAt: a.checkedAt,
    checkFailed: a.checkFailed,
    checkOutcome: a.checkOutcome,
    extraAccountsIgnored: a.extraAccountsIgnored,
  };
}

// The `quota` and `login` topics carry JSON with snake_case field names (pkg/client/accounts.go).
export interface WireJsonQuotaWindow {
  readonly name?: string;
  readonly utilization?: number;
  readonly resets_at?: string;
  readonly status?: string;
  readonly group?: string;
  readonly label?: string;
}

export interface WireJsonAccount {
  readonly vendor?: string;
  readonly state?: string;
  readonly paused_until?: string;
  readonly login?: string;
  readonly quota_known?: boolean;
  readonly quota_gate?: number;
  readonly windows?: readonly WireJsonQuotaWindow[];
  readonly updated_at?: string;
  readonly cli?: string;
  readonly checked_at?: string;
  readonly check_failed?: boolean;
  readonly check_outcome?: string;
  readonly extra_accounts_ignored?: string;
}

export interface WireJsonQuotaSnapshot {
  readonly accounts?: readonly WireJsonAccount[];
}

export interface WireJsonLoginProgress {
  readonly vendor?: string;
  readonly login_id?: string;
  readonly state?: string;
  readonly prompt?: string;
}

export interface WireJsonLoginSnapshot {
  readonly logins?: readonly WireJsonLoginProgress[];
}

export function accountFromJson(raw: WireJsonAccount): AccountVM {
  return {
    vendor: raw.vendor ?? "",
    state: raw.state ?? "",
    pausedUntil: raw.paused_until ?? "",
    login: raw.login ?? "",
    quotaKnown: raw.quota_known ?? false,
    quotaGate: sanitizeQuotaGate(raw.quota_gate ?? 0),
    windows: (raw.windows ?? []).map((w) => ({
      name: w.name ?? "",
      utilization: typeof w.utilization === "number" && Number.isFinite(w.utilization) ? w.utilization : 0,
      resetsAt: w.resets_at ?? "",
      status: w.status ?? "",
      group: w.group ?? "",
      label: w.label ?? "",
    })),
    updatedAt: raw.updated_at ?? "",
    cli: raw.cli ?? "",
    checkedAt: raw.checked_at ?? "",
    checkFailed: raw.check_failed ?? false,
    checkOutcome: raw.check_outcome ?? "",
    extraAccountsIgnored: raw.extra_accounts_ignored ?? "",
  };
}

export function loginProgressFromJson(raw: WireJsonLoginProgress): LoginProgressVM {
  return {
    vendor: raw.vendor ?? "",
    loginId: raw.login_id ?? "",
    state: raw.state ?? "",
    prompt: raw.prompt ?? "",
  };
}
