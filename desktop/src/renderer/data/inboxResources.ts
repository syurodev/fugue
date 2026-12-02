// Read-only supporting data hooks for the approvals inbox: saved secret
// metadata (for secret-question pickers), vault lock status (for gating
// "Save to Secret Store"), and session summaries (for workspace scoping and
// "Open session"). Protobuf types stay inside this file.

import { Code, ConnectError, createClient } from "@connectrpc/connect";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useMemo } from "react";
import { SecretScopeKind as ProtoSecretScopeKind, type SecretMeta, SecretService } from "../../gen/fugue/secrets/v1/secrets_pb";
import { VaultService, type VaultStatus } from "../../gen/fugue/vault/v1/vault_pb";
import { Vendor, VendorService, type VendorSession } from "../../gen/fugue/vendors/v1/vendors_pb";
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

function isUnimplemented(error: unknown): boolean {
  return ConnectError.from(error).code === Code.Unimplemented;
}

export function useInboxSecrets(): {
  readonly secrets: readonly SecretMetaVM[];
  readonly isLoading: boolean;
  readonly refetch: () => void;
} {
  const data = useHostData();
  const query = useQuery({
    queryKey: INBOX_SECRETS_QUERY_KEY,
    staleTime: 10_000,
    refetchOnMount: "always",
    queryFn: async (): Promise<readonly SecretMetaVM[]> => {
      if (!data.transport) return [];
      const client = createClient(SecretService, data.transport);
      try {
        const res = await client.listSecrets({});
        return res.secrets.map(secretMetaFromProto);
      } catch (error) {
        if (isUnimplemented(error)) return [];
        throw error;
      }
    },
  });
  return {
    secrets: query.data ?? [],
    isLoading: query.isPending,
    refetch: () => void query.refetch(),
  };
}

export function useInboxVaultStatus(): {
  readonly status: VaultStatusVM;
  readonly isLoading: boolean;
  readonly refetch: () => void;
} {
  const data = useHostData();
  const query = useQuery({
    queryKey: INBOX_VAULT_QUERY_KEY,
    staleTime: 5_000,
    refetchOnMount: "always",
    queryFn: async (): Promise<VaultStatusVM> => {
      if (!data.transport) return { state: "unknown", unlocked: false };
      const client = createClient(VaultService, data.transport);
      try {
        const res = await client.getStatus({});
        return vaultStatusFromProto(res.status);
      } catch (error) {
        if (isUnimplemented(error)) return { state: "unknown", unlocked: false };
        throw error;
      }
    },
  });
  return {
    status: query.data ?? { state: "unknown", unlocked: false },
    isLoading: query.isPending,
    refetch: () => void query.refetch(),
  };
}

export function useInboxSessions(): {
  readonly sessionsById: Readonly<Record<string, SessionSummaryVM>>;
  readonly isLoading: boolean;
} {
  const data = useHostData();
  const query = useQuery({
    queryKey: INBOX_SESSIONS_QUERY_KEY,
    staleTime: 10_000,
    refetchOnMount: "always",
    queryFn: async (): Promise<readonly SessionSummaryVM[]> => {
      if (!data.transport) return [];
      const client = createClient(VendorService, data.transport);
      try {
        const res = await client.listSessions({});
        return res.sessions.map(sessionSummaryFromProto);
      } catch (error) {
        if (isUnimplemented(error)) return [];
        throw error;
      }
    },
  });
  const sessionsById = useMemo(() => {
    const out: Record<string, SessionSummaryVM> = {};
    for (const session of query.data ?? []) {
      out[session.sessionId] = session;
    }
    return out;
  }, [query.data]);
  return { sessionsById, isLoading: query.isPending };
}

export function useInvalidateInboxSecrets(): () => void {
  const queryClient = useQueryClient();
  return () => {
    void queryClient.invalidateQueries({ queryKey: INBOX_SECRETS_QUERY_KEY });
  };
}
