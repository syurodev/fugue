import { QueryClient, QueryObserver } from "@tanstack/react-query";
import { describe, expect, it } from "vitest";
import { queryKeys } from "./queryKeys";
import type { SshActions } from "./sshActions";
import { withSshInvalidation } from "./sshCache";
import type { SshConfigVM } from "./sshTypes";

const saved = { id: "cfg-new", name: "New" } as SshConfigVM;

describe("withSshInvalidation (FUG-287)", () => {
  it("resolves a write only after the lists on screen were read again, so the saved configuration is in the list the view selects from", async () => {
    const client = new QueryClient();
    let hostList: readonly string[] = ["cfg-old"];
    const reads: (readonly string[])[] = [];
    const observer = new QueryObserver(client, {
      queryKey: queryKeys.sshConfigs("ws-1"),
      queryFn: async () => {
        // The read finishes a little after it starts, like a real one.
        await Promise.resolve();
        reads.push(hostList);
        return hostList;
      },
    });
    const stop = observer.subscribe(() => undefined);
    await client.fetchQuery({ queryKey: queryKeys.sshConfigs("ws-1"), queryFn: async () => hostList });
    const actions = {
      save: async () => {
        hostList = ["cfg-old", "cfg-new"];
        return saved;
      },
    } as unknown as SshActions;
    const wrapped = withSshInvalidation(actions, client);
    await wrapped.save({} as never);
    // By the time the save resolves, the cached list is the fresh one.
    expect(client.getQueryData(queryKeys.sshConfigs("ws-1"))).toEqual(["cfg-old", "cfg-new"]);
    expect(reads.at(-1)).toEqual(["cfg-old", "cfg-new"]);
    stop();
  });

  it("marks the lists stale after a refused write too", async () => {
    const client = new QueryClient();
    let reads = 0;
    const observer = new QueryObserver(client, { queryKey: queryKeys.sshConfigs(""), queryFn: async () => ++reads });
    const stop = observer.subscribe(() => undefined);
    await client.fetchQuery({ queryKey: queryKeys.sshConfigs(""), queryFn: async () => reads });
    const before = reads;
    const wrapped = withSshInvalidation(
      {
        save: async () => {
          throw new Error("refused");
        },
      } as unknown as SshActions,
      client,
    );
    await expect(wrapped.save({} as never)).rejects.toThrow("refused");
    expect(reads).toBeGreaterThan(before);
    stop();
  });
});
