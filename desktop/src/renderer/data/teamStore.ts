// The channel lines of the teams being watched: the `team:<id>` snapshot and
// events, and the pages read for older history, in one store. A team's state
// goes when its last view lets go, since nothing keeps it current any more.

import { createStore, type StoreApi } from "zustand/vanilla";
import { mergeLines } from "./teamChannelModel";
import type { ChannelLineVM } from "./teamTypes";

export interface TeamChannelState {
  /** Oldest first. */
  readonly lines: readonly ChannelLineVM[];
  /** The oldest line of the channel is held: a page came back shorter than asked. */
  readonly historyEnd: boolean;
}

export const EMPTY_CHANNEL: TeamChannelState = { lines: [], historyEnd: false };

export interface TeamStoreState {
  readonly channels: Readonly<Record<string, TeamChannelState>>;
  /** A topic snapshot: the newest lines, merged with what is held (a replay replaces by number). */
  snapshot(teamId: string, lines: readonly ChannelLineVM[]): void;
  appended(teamId: string, line: ChannelLineVM): void;
  /** An older page read through PageChannel; fewer lines than `limit` means the history ended. */
  paged(teamId: string, lines: readonly ChannelLineVM[], limit: number): void;
  /** The newest page read again, for example after the vault unlocked and sealed lines can be opened. */
  refreshed(teamId: string, lines: readonly ChannelLineVM[]): void;
  release(teamId: string): void;
  resetAll(): void;
}

export type TeamStore = StoreApi<TeamStoreState>;

export const channelOf = (state: TeamStoreState, teamId: string): TeamChannelState => state.channels[teamId] ?? EMPTY_CHANNEL;

export function createTeamStore(): TeamStore {
  return createStore<TeamStoreState>()((set, get) => {
    const update = (teamId: string, change: (held: TeamChannelState) => TeamChannelState): void => {
      const held = channelOf(get(), teamId);
      const next = change(held);
      if (next !== held) set((s) => ({ channels: { ...s.channels, [teamId]: next } }));
    };
    const merged = (held: TeamChannelState, lines: readonly ChannelLineVM[]): TeamChannelState => {
      const next = mergeLines(held.lines, lines);
      return next === held.lines ? held : { ...held, lines: next };
    };
    return {
      channels: {},
      snapshot: (teamId, lines) => update(teamId, (h) => merged(h, lines)),
      appended: (teamId, line) => update(teamId, (h) => merged(h, [line])),
      paged: (teamId, lines, limit) => update(teamId, (h) => ({ ...merged(h, lines), historyEnd: h.historyEnd || lines.length < limit })),
      refreshed: (teamId, lines) => update(teamId, (h) => merged(h, lines)),
      release(teamId) {
        set((s) => {
          if (!(teamId in s.channels)) return s;
          const { [teamId]: _released, ...rest } = s.channels;
          return { channels: rest };
        });
      },
      resetAll: () => set({ channels: {} }),
    };
  });
}
