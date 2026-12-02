// Read-only supporting data hooks for the approvals inbox: saved secret
// metadata (for secret-question pickers), vault lock status (for gating
// "Save to Secret Store"), and session summaries (for workspace scoping and
// "Open session"). Protobuf types stay inside this file.

import { type Client, Code, ConnectError, createClient, type Transport } from "@connectrpc/connect";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useMemo } from "react";
import { SecretScopeKind as ProtoSecretScopeKind, type SecretMeta, SecretService } from "../../gen/fugue/secrets/v1/secrets_pb";
import { VaultService, type VaultStatus } from "../../gen/fugue/vault/v1/vault_pb";
import { Vendor, VendorService, type VendorSession } from "../../gen/fugue/vendors/v1/vendors_pb";
import { publicCodeOf } from "../rpc/errorDetails";
import { useHostData } from "./HostDataProvider";

export type SecretScopeKind = "global" | "workspace";

export interface SecretMetaVM {
  readonly secretId: string;
  readonly scopeKind: SecretScopeKind;
  readonly scopeId: string;
  readonly name: string;
  readonly description: string;
}

export interface VaultStatusVM {
  readonly state: string;
  readonly unlocked: boolean;
}

export interface SessionSummaryVM {
  readonly sessionId: string;
  readonly workspaceId: string;
  readonly vendor: string;
  readonly model: string;
}

export const INBOX_SECRETS_QUERY_KEY = ["inbox", "secrets"] as const;
export const INBOX_VAULT_QUERY_KEY = ["inbox", "vault-status"] as const;
export const INBOX_SESSIONS_QUERY_KEY = ["inbox", "sessions"] as const;

export function scopeKindFromProto(kind: ProtoSecretScopeKind): SecretScopeKind {
  return kind === ProtoSecretScopeKind.WORKSPACE ? "workspace" : "global";
}

export function secretMetaFromProto(meta: SecretMeta): SecretMetaVM {
  return {
    secretId: meta.secretId,
    scopeKind: scopeKindFromProto(meta.scopeKind),
    scopeId: meta.scopeId,
    name: meta.name,
    description: meta.description,
  };
}

export function vaultStatusFromProto(status: VaultStatus | undefined): VaultStatusVM {
  const state = status?.state ?? "unknown";
  return { state, unlocked: state === "unlocked" };
}

export function vendorNameFromProto(vendor: Vendor): string {
  switch (vendor) {
    case Vendor.CLAUDE:
      return "claude";
    case Vendor.CODEX:
      return "codex";
    case Vendor.AGY:
      return "agy";
    default:
      return "session";
  }
}

export function sessionSummaryFromProto(session: VendorSession): SessionSummaryVM {
  return {
    sessionId: session.sessionId,
    workspaceId: session.workspaceId,
    vendor: vendorNameFromProto(session.vendor),
    model: session.model,
  };
}

/** Returns global secrets plus workspace secrets matching `workspaceId`. */
export function secretsForScope(secrets: readonly SecretMetaVM[], workspaceId: string): readonly SecretMetaVM[] {
  return secrets.filter((s) => s.scopeKind === "global" || (workspaceId !== "" && s.scopeKind === "workspace" && s.scopeId === workspaceId));
}

export type InboxResourceErrorKind = "unavailable" | "permission_denied" | "unimplemented" | "failed";

export interface InboxResourceError {
  readonly kind: InboxResourceErrorKind;
  /** Host ErrorDetail public code when present (never parsed from message text). */
  readonly publicCode?: string;
}

/**
 * Classifies a supporting resource RPC failure strictly by the host's public
 * ErrorDetail code and Connect status code; raw message text is never inspected.
 */
export function toInboxResourceError(error: unknown): InboxResourceError {
  const failure = ConnectError.from(error);
  const publicCode = publicCodeOf(failure);
  if (publicCode === "vault.locked" || publicCode === "auth.unauthorized" || failure.code === Code.PermissionDenied || failure.code === Code.Unauthenticated) {
    return publicCode ? { kind: "permission_denied", publicCode } : { kind: "permission_denied" };
  }
  if (publicCode === "host.unavailable" || failure.code === Code.Unavailable || failure.code === Code.DeadlineExceeded) {
    return publicCode ? { kind: "unavailable", publicCode } : { kind: "unavailable" };
  }
  if (publicCode === "rpc.unimplemented" || failure.code === Code.Unimplemented) {
    return publicCode ? { kind: "unimplemented", publicCode } : { kind: "unimplemented" };
  }
  return publicCode ? { kind: "failed", publicCode } : { kind: "failed" };
}

interface InboxServiceClients {
  readonly secrets: Client<typeof SecretService>;
  readonly vault: Client<typeof VaultService>;
  readonly vendor: Client<typeof VendorService>;
}

const clientsByTransport = new WeakMap<Transport, InboxServiceClients>();

function getInboxClients(transport: Transport): InboxServiceClients {
  let cached = clientsByTransport.get(transport);
  if (!cached) {
    cached = {
      secrets: createClient(SecretService, transport),
      vault: createClient(VaultService, transport),
      vendor: createClient(VendorService, transport),
    };
    clientsByTransport.set(transport, cached);
  }
  return cached;
}

export function useInboxSecrets(): {
  readonly secrets: readonly SecretMetaVM[];
  readonly isLoading: boolean;
  readonly error: InboxResourceError | null;
  readonly refetch: () => void;
} {
  const data = useHostData();
  const { secrets: client } = useMemo(() => getInboxClients(data.transport), [data.transport]);
  const query = useQuery({
    queryKey: INBOX_SECRETS_QUERY_KEY,
    staleTime: 10_000,
    refetchOnMount: "always",
    queryFn: async (): Promise<readonly SecretMetaVM[]> => {
      const res = await client.listSecrets({});
      return res.secrets.map(secretMetaFromProto);
    },
  });
  return {
    secrets: query.data ?? [],
    isLoading: query.isPending,
    error: query.error ? toInboxResourceError(query.error) : null,
    refetch: () => void query.refetch(),
  };
}

export function useInboxVaultStatus(): {
  readonly status: VaultStatusVM;
  readonly isLoading: boolean;
  readonly error: InboxResourceError | null;
  readonly refetch: () => void;
} {
  const data = useHostData();
  const { vault: client } = useMemo(() => getInboxClients(data.transport), [data.transport]);
  const query = useQuery({
    queryKey: INBOX_VAULT_QUERY_KEY,
    staleTime: 5_000,
    refetchOnMount: "always",
    queryFn: async (): Promise<VaultStatusVM> => {
      const res = await client.getStatus({});
      return vaultStatusFromProto(res.status);
    },
  });
  return {
    status: query.data ?? { state: "unknown", unlocked: false },
    isLoading: query.isPending,
    error: query.error ? toInboxResourceError(query.error) : null,
    refetch: () => void query.refetch(),
  };
}

export function useInboxSessions(): {
  readonly sessionsById: Readonly<Record<string, SessionSummaryVM>>;
  readonly isLoading: boolean;
  readonly error: InboxResourceError | null;
  readonly refetch: () => void;
} {
  const data = useHostData();
  const { vendor: client } = useMemo(() => getInboxClients(data.transport), [data.transport]);
  const query = useQuery({
    queryKey: INBOX_SESSIONS_QUERY_KEY,
    staleTime: 10_000,
    refetchOnMount: "always",
    queryFn: async (): Promise<readonly SessionSummaryVM[]> => {
      const res = await client.listSessions({});
      return res.sessions.map(sessionSummaryFromProto);
    },
  });
  const sessionsById = useMemo(() => {
    const out: Record<string, SessionSummaryVM> = {};
    for (const session of query.data ?? []) {
      out[session.sessionId] = session;
    }
    return out;
  }, [query.data]);
  return {
    sessionsById,
    isLoading: query.isPending,
    error: query.error ? toInboxResourceError(query.error) : null,
    refetch: () => void query.refetch(),
  };
}

export function useInvalidateInboxSecrets(): () => void {
  const queryClient = useQueryClient();
  return () => {
    void queryClient.invalidateQueries({ queryKey: INBOX_SECRETS_QUERY_KEY });
  };
}
