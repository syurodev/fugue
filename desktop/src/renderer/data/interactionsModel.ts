// The pending-interactions read model: pure functions over one immutable
// state. A request is pinned to (requestId, incarnation); the model tracks one
// host incarnation, and a snapshot of another one replaces everything.

import type { PendingInteractionVM } from "./types";

export interface InteractionsState {
  /** The host incarnation the items belong to; empty before any snapshot named one. */
  readonly incarnation: string;
  /** The highest `interaction` topic sequence the state reflects. */
  readonly sequence: number;
  readonly hasSnapshot: boolean;
  /** Pending requests in arrival order. */
  readonly items: readonly PendingInteractionVM[];
}

export const EMPTY_INTERACTIONS: InteractionsState = { incarnation: "", sequence: 0, hasSnapshot: false, items: [] };

const isPinned = (r: PendingInteractionVM): boolean => r.requestId !== "" && r.incarnation !== "";

/**
 * Replaces the state with a snapshot (the topic's or ListPending's). A snapshot
 * older than what is applied is ignored; one from another incarnation drops
 * the old state first. Nothing of the old state is merged in.
 */
export function applySnapshot(state: InteractionsState, incarnationId: string, sequence: number, requests: readonly PendingInteractionVM[]): InteractionsState {
  let incarnation = incarnationId;
  if (incarnation === "") incarnation = requests[0]?.incarnation ?? "";
  let base = state;
  if (incarnation !== "" && incarnation !== state.incarnation) base = { ...EMPTY_INTERACTIONS, incarnation };
  if (base.hasSnapshot && sequence < base.sequence) return state;
  const items: PendingInteractionVM[] = [];
  const at = new Map<string, number>();
  for (const request of requests) {
    if (!isPinned(request) || (base.incarnation !== "" && request.incarnation !== base.incarnation)) continue;
    const held = at.get(request.requestId);
    if (held === undefined) {
      at.set(request.requestId, items.length);
      items.push(request);
    } else {
      items[held] = request;
    }
  }
  return { incarnation: base.incarnation, sequence, hasSnapshot: true, items };
}

/** True when an event at `sequence` was already applied (a replay after a reconnect). */
export function isStaleEvent(state: InteractionsState, sequence: number): boolean {
  return state.hasSnapshot && sequence > 0 && sequence <= state.sequence;
}

export function applyRequested(state: InteractionsState, sequence: number, request: PendingInteractionVM): InteractionsState {
  if (isStaleEvent(state, sequence)) return state;
  const next = { ...state, sequence: Math.max(state.sequence, sequence) };
  if (!isPinned(request)) return next;
  const incarnation = state.incarnation === "" ? request.incarnation : state.incarnation;
  if (request.incarnation !== incarnation) return next;
  const index = state.items.findIndex((r) => r.requestId === request.requestId);
  const items = index < 0 ? [...state.items, request] : state.items.map((r, i) => (i === index ? request : r));
  return { ...next, incarnation, items };
}

export function applyResolved(state: InteractionsState, sequence: number, requestId: string): InteractionsState {
  if (isStaleEvent(state, sequence)) return state;
  return { ...removeRequest(state, requestId), sequence: Math.max(state.sequence, sequence) };
}

/** Removes a request that is no longer pending (resolved, answered here, expired). */
export function removeRequest(state: InteractionsState, requestId: string): InteractionsState {
  if (!state.items.some((r) => r.requestId === requestId)) return state;
  return { ...state, items: state.items.filter((r) => r.requestId !== requestId) };
}
