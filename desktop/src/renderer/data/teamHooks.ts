// The hooks of the team proposal card and the team board (FUG-147). Reads are
// queries that the `team:<id>` topic marks stale; the channel lines come from
// the team store; every write runs through a guard that refuses a second call
// while one is pending.

import { useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { useStore } from "zustand";
import { VENDOR_IDS, type VendorId, type VendorModelsVM } from "./composerTypes";
import { useHostData } from "./HostDataProvider";
import { queryKeys } from "./queryKeys";
import type { ReadPositions } from "./readCursors";
import { classifyTeamError } from "./teamMappers";
import { channelOf } from "./teamStore";
import { reuseView } from "./teamTreeModel";
import {
  type ChannelLineVM,
  type FollowUpInput,
  type FollowUpResultVM,
  type PostChannelInput,
  type PruneResultVM,
  type RecoverDecision,
  type TaskControlInput,
  type TaskNodeVM,
  TeamFailure,
  type TeamSummaryVM,
  type TeamViewVM,
} from "./teamTypes";
import { useEffectiveConfig } from "./workspaceHooks";

/** The id the host reads the whole team's diff under (GetTeam's diff_task_id). */
export const TEAM_DIFF_ID = "@team";

export interface TeamRead<T> {
  readonly data: T | undefined;
  readonly isLoading: boolean;
  readonly error: TeamFailure | null;
  readonly refetch: () => void;
}

const asFailure = (error: unknown): TeamFailure | null => (error === null || error === undefined ? null : classifyTeamError(error));

/** Every team the host lists, newest activity first. */
export function useTeamList(): TeamRead<readonly TeamSummaryVM[]> {
  const data = useHostData();
  const q = useQuery({
    queryKey: queryKeys.teams,
    queryFn: async () => [...(await data.teams.actions.listTeams())].sort((a, b) => b.updatedAtMs - a.updatedAtMs),
    staleTime: 5000,
    refetchOnMount: "always",
  });
  return { data: q.data, isLoading: q.isPending, error: asFailure(q.error), refetch: () => void q.refetch() };
}

/**
 * One team's read model. Mounting subscribes to the team's topic; the topic
 * marks the read stale, and an unchanged task keeps its object so a memoised
 * card is not drawn again.
 */
export function useTeamView(teamId: string): TeamRead<TeamViewVM> {
  const data = useHostData();
  const client = useQueryClient();
  useEffect(() => (teamId === "" ? undefined : data.teams.watch(teamId)), [data, teamId]);
  const key = queryKeys.team(teamId);
  const q = useQuery({
    queryKey: key,
    queryFn: async () => reuseView(client.getQueryData<TeamViewVM>(key), await data.teams.actions.getTeam(teamId)),
    enabled: teamId !== "",
    staleTime: 5000,
    refetchOnMount: "always",
  });
  return { data: q.data, isLoading: teamId !== "" && q.isPending, error: asFailure(q.error), refetch: () => void q.refetch() };
}

/** The diff of one task, or of the whole team when `taskId` is empty; read when `enabled`. */
export function useTeamDiff(teamId: string, taskId: string, enabled: boolean): TeamRead<TeamViewVM> {
  const data = useHostData();
  const q = useQuery({
    queryKey: queryKeys.teamDiff(teamId, taskId),
    queryFn: () => data.teams.actions.getTeam(teamId, taskId === "" ? TEAM_DIFF_ID : taskId),
    enabled: enabled && teamId !== "",
    staleTime: 0,
    refetchOnMount: "always",
  });
  // A diff read before the vault locked stays cached; it must not be shown once the read is off.
  return { data: enabled ? q.data : undefined, isLoading: enabled && q.isPending, error: enabled ? asFailure(q.error) : null, refetch: () => void q.refetch() };
}

export interface TeamChannelRead {
  /** Oldest first. */
  readonly lines: readonly ChannelLineVM[];
  readonly historyEnd: boolean;
  readonly isLoadingOlder: boolean;
  readonly olderError: TeamFailure | null;
  readonly loadOlder: () => void;
}

/** The lines the topic and the older pages gave for a team. */
export function useTeamChannel(teamId: string): TeamChannelRead {
  const data = useHostData();
  const channel = useStore(data.teams.store, (s) => channelOf(s, teamId));
  const [loading, setLoading] = useState(false);
  const [olderError, setOlderError] = useState<TeamFailure | null>(null);
  const inFlight = useRef(false);
  const loadOlder = useCallback(() => {
    if (inFlight.current || teamId === "") return;
    inFlight.current = true;
    setLoading(true);
    setOlderError(null);
    data.teams
      .loadOlder(teamId)
      .catch((error: unknown) => setOlderError(classifyTeamError(error)))
      .finally(() => {
        inFlight.current = false;
        setLoading(false);
      });
  }, [data, teamId]);
  return { lines: channel.lines, historyEnd: channel.historyEnd, isLoadingOlder: loading, olderError, loadOlder };
}

/** Opens sealed lines once the vault unlocks: when `locked` turns false the newest page is read again. */
export function useReopenSealedLines(teamId: string, locked: boolean | undefined): void {
  const data = useHostData();
  const was = useRef<boolean | undefined>(undefined);
  useEffect(() => {
    const before = was.current;
    was.current = locked;
    if (teamId !== "" && locked === false && before !== false) void data.teams.reloadChannel(teamId).catch(() => undefined);
  }, [data, teamId, locked]);
}

export interface ReadCursorState {
  readonly positions: ReadPositions;
  readonly advance: (thread: string, seq: number) => void;
}

/** The newest `#n` seen in each thread of a team; it survives closing and reopening the board. */
export function useReadCursor(teamId: string): ReadCursorState {
  const data = useHostData();
  const positions = useSyncExternalStore(
    data.teams.cursors.subscribe,
    () => data.teams.cursors.get(teamId),
    () => data.teams.cursors.get(teamId),
  );
  const advance = useCallback((thread: string, seq: number) => void data.teams.cursors.advance(teamId, thread, seq), [data, teamId]);
  return { positions, advance };
}

export type CallResult<R> = { readonly ok: true; readonly value: R } | { readonly ok: false; readonly error: TeamFailure };

export interface TeamCall<A, R> {
  /** Runs the call; a second call while one is pending is refused with a `busy` failure. */
  readonly run: (arg: A) => Promise<CallResult<R>>;
  readonly isPending: boolean;
}

function useTeamCall<A, R>(call: (arg: A) => Promise<R>, settled?: () => void): TeamCall<A, R> {
  const [isPending, setPending] = useState(false);
  const inFlight = useRef(false);
  const run = useCallback(
    async (arg: A): Promise<CallResult<R>> => {
      if (inFlight.current) return { ok: false, error: new TeamFailure("busy") };
      inFlight.current = true;
      setPending(true);
      try {
        return { ok: true, value: await call(arg) };
      } catch (error) {
        return { ok: false, error: classifyTeamError(error) };
      } finally {
        inFlight.current = false;
        setPending(false);
        settled?.();
      }
    },
    [call, settled],
  );
  return { run, isPending };
}

/**
 * Posts one message. A retry of the same message after a failure reuses its
 * command id, so a post whose answer was lost is never posted twice.
 */
export function usePostChannelMessage(): TeamCall<PostChannelInput, number> {
  const data = useHostData();
  const attempt = useRef<{ readonly key: string; readonly id: string } | null>(null);
  const call = useCallback(
    async (input: PostChannelInput) => {
      const key = `${input.teamId}\u0000${input.threadTaskId}\u0000${input.toTaskId}\u0000${input.text}`;
      if (attempt.current?.key !== key) attempt.current = { key, id: crypto.randomUUID() };
      const seq = await data.teams.actions.postChannelMessage(input, attempt.current.id);
      attempt.current = null;
      return seq;
    },
    [data],
  );
  return useTeamCall(call);
}

export interface RecoverInput {
  readonly teamId: string;
  readonly taskId: string;
  readonly decision: RecoverDecision;
}

/** Recovers an unknown task. A retry of the same decision after a failure reuses its command id, so a decision whose answer was lost is applied once. */
export function useRecoverTask(): TeamCall<RecoverInput, TaskNodeVM> {
  const data = useHostData();
  const client = useQueryClient();
  const attempt = useRef<{ readonly key: string; readonly id: string } | null>(null);
  const call = useCallback(
    async (input: RecoverInput) => {
      const key = `${input.teamId}\u0000${input.taskId}\u0000${input.decision}`;
      if (attempt.current?.key !== key) attempt.current = { key, id: crypto.randomUUID() };
      const node = await data.teams.actions.recoverTask(input.teamId, input.taskId, input.decision, attempt.current.id);
      attempt.current = null;
      return node;
    },
    [data],
  );
  const settled = useCallback(() => void client.invalidateQueries({ queryKey: queryKeys.teamsAll }), [client]);
  return useTeamCall(call, settled);
}

/** Follows up a done task. A retry of the same message after a failure reuses its command id, so a follow-up whose answer was lost is created once. */
export function useFollowUpTask(): TeamCall<FollowUpInput, FollowUpResultVM> {
  const data = useHostData();
  const client = useQueryClient();
  const attempt = useRef<{ readonly key: string; readonly id: string } | null>(null);
  const call = useCallback(
    async (input: FollowUpInput) => {
      const key = [input.teamId, input.taskId, input.message, ...input.writeScope].join("\u0000");
      if (attempt.current?.key !== key) attempt.current = { key, id: crypto.randomUUID() };
      const result = await data.teams.actions.followUpTask(input, attempt.current.id);
      attempt.current = null;
      return result;
    },
    [data],
  );
  const settled = useCallback(() => void client.invalidateQueries({ queryKey: queryKeys.teamsAll }), [client]);
  return useTeamCall(call, settled);
}

export function usePruneWorktrees(): TeamCall<undefined, PruneResultVM> {
  const data = useHostData();
  const call = useCallback(() => data.teams.actions.pruneWorktrees(), [data]);
  return useTeamCall(call);
}

/** The revision a caller last read: a stale one makes the host refuse the write with `revision_conflict`. */
function useControlCall(action: "stopTask" | "restartTask"): TeamCall<TaskControlInput, TaskNodeVM> {
  const data = useHostData();
  const client = useQueryClient();
  const attempt = useRef<{ readonly key: string; readonly id: string } | null>(null);
  const call = useCallback(
    async (input: TaskControlInput) => {
      const key = `${action}\u0000${input.teamId}\u0000${input.taskId}`;
      if (attempt.current?.key !== key) attempt.current = { key, id: crypto.randomUUID() };
      const node = await data.teams.actions[action](input, attempt.current.id);
      attempt.current = null;
      return node;
    },
    [data, action],
  );
  const settled = useCallback(() => void client.invalidateQueries({ queryKey: queryKeys.teamsAll }), [client]);
  return useTeamCall(call, settled);
}

/** Stops one active task; a retry after a failure reuses its command id, so the stop is applied once. */
export function useStopTask(): TeamCall<TaskControlInput, TaskNodeVM> {
  return useControlCall("stopTask");
}

/** Restarts a stopped or failed task; a retry after a failure reuses its command id, so one attempt is queued. */
export function useRestartTask(): TeamCall<TaskControlInput, TaskNodeVM> {
  return useControlCall("restartTask");
}

export interface RoleOption {
  readonly name: string;
  readonly vendor: string;
  readonly model: string;
}

const isRecord = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
const text = (v: unknown): string => (typeof v === "string" ? v : "");

/** The roles of the workspace catalog in an effective config's values (`Roles`: name, vendor, model). */
export function rolesFromConfig(values: Readonly<Record<string, unknown>>): readonly RoleOption[] {
  const entries = values.Roles;
  if (!Array.isArray(entries)) return [];
  const roles: RoleOption[] = [];
  for (const entry of entries) {
    if (!isRecord(entry)) continue;
    const name = text(entry.Name);
    if (name !== "") roles.push({ name, vendor: text(entry.Vendor), model: text(entry.Model) });
  }
  return roles;
}

/** The role catalog of a workspace; undefined while it is read or when it could not be. */
export function useRoleCatalog(workspaceId: string): readonly RoleOption[] | undefined {
  const config = useEffectiveConfig(workspaceId);
  const values = config.data?.values;
  return useMemo(() => (values ? rolesFromConfig(values) : undefined), [values]);
}

/** The model list each vendor answered, for the vendors whose list could be read; the proposal card reads the per-model effort levels from it. */
export function useVendorModelLists(vendors: readonly string[]): ReadonlyMap<string, VendorModelsVM> {
  const data = useHostData();
  const knownKey = [...new Set(vendors)]
    .filter((v) => VENDOR_IDS.some((id) => id === v))
    .sort()
    .join(",");
  const known = useMemo(() => (knownKey === "" ? [] : knownKey.split(",")).filter((v): v is VendorId => VENDOR_IDS.some((id) => id === v)), [knownKey]);
  const combine = useCallback(
    (results: readonly { readonly data?: VendorModelsVM }[]) => {
      const map = new Map<string, VendorModelsVM>();
      known.forEach((vendor, i) => {
        const read = results[i]?.data;
        if (read && read.unavailableReason === "") map.set(vendor, read);
      });
      return map;
    },
    [known],
  );
  return useQueries({
    queries: known.map((vendor) => ({
      queryKey: queryKeys.vendorModels(vendor, ""),
      queryFn: () => data.composer.listVendorModels(vendor, "", false),
      staleTime: 60_000,
    })),
    combine,
  });
}

/** The models each vendor lists, for the vendors whose list could be read; a vendor with no list is left out. */
export function useVendorModelSets(vendors: readonly string[]): ReadonlyMap<string, ReadonlySet<string>> {
  const data = useHostData();
  const knownKey = [...new Set(vendors)]
    .filter((v) => VENDOR_IDS.some((id) => id === v))
    .sort()
    .join(",");
  const known = useMemo(() => (knownKey === "" ? [] : knownKey.split(",")).filter((v): v is VendorId => VENDOR_IDS.some((id) => id === v)), [knownKey]);
  // `combine` runs only when a read changes, so the map keeps its identity between renders.
  const combine = useCallback(
    (results: readonly { readonly data?: Awaited<ReturnType<typeof data.composer.listVendorModels>> }[]) => {
      const map = new Map<string, ReadonlySet<string>>();
      known.forEach((vendor, i) => {
        const read = results[i]?.data;
        if (read && read.unavailableReason === "" && read.models.length > 0) map.set(vendor, new Set(read.models.map((m) => m.id)));
      });
      return map;
    },
    [known],
  );
  return useQueries({
    queries: known.map((vendor) => ({
      queryKey: queryKeys.vendorModels(vendor, ""),
      queryFn: () => data.composer.listVendorModels(vendor, "", false),
      staleTime: 60_000,
    })),
    combine,
  });
}
