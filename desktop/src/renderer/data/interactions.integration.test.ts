// The interaction data layer against the fake host: ListPending and the live
// `interaction` topic feed one shared state, and Answer changes it for every
// consumer at once.

import { create } from "@bufbuild/protobuf";
import { Code, ConnectError } from "@connectrpc/connect";
import { describe, expect, it } from "vitest";
import { type AnswerRequest, AnswerResponseSchema, ListPendingResponseSchema } from "../../gen/fugue/interaction/v1/interaction_pb";
import { hostError } from "../../testing/fakeHost";
import { until } from "../../testing/harness";
import { classifyAnswerError } from "./interactionActions";
import { jsonBytes, pending, pendingJson, pendingObject } from "./testing/dataFixtures";
import { type DataLayer, eventMessage, snapshotMessage, startDataLayer } from "./testing/dataHarness";
import { AnswerInteractionError } from "./types";

const requestIds = (layer: DataLayer) => layer.data.store.getState().interactions.items.map((r) => r.requestId);

const snapshotOf = (incarnation: string, sequence: number, ...ids: string[]) =>
  snapshotMessage(sequence, incarnation, jsonBytes(ids.map((id) => pendingObject(id, { incarnation }))));

/** A host whose `interaction` topic starts with the given snapshot. */
const interactionTopic = (message: ReturnType<typeof snapshotOf>) => (request: { topic: string }) => (request.topic === "interaction" ? [message] : []);

describe("pending interactions", () => {
  it("seeds the state from ListPending", async () => {
    const layer = await startDataLayer({
      interaction: { listPending: () => create(ListPendingResponseSchema, { requests: [pending("a"), pending("b")], sequence: 4n }) },
    });
    await layer.data.interactions.listPending();
    expect(requestIds(layer)).toEqual(["a", "b"]);
    expect(layer.data.store.getState().interactions).toMatchObject({ incarnation: "inc-A", sequence: 4 });
  });

  it("follows the topic: the snapshot, then requested and resolved events", async () => {
    const layer = await startDataLayer({}, interactionTopic(snapshotOf("inc-A", 5, "a")));
    await until(() => requestIds(layer).join() === "a");

    layer.feeds.push("interaction", eventMessage(6, "requested", pendingJson("b")));
    layer.feeds.push("interaction", eventMessage(7, "requested", pendingJson("c")));
    layer.feeds.push("interaction", eventMessage(8, "resolved", jsonBytes({ request_id: "a", outcome: "allowed_once" })));
    await until(() => requestIds(layer).join() === "b,c");
  });

  it("ignores a ListPending read that is older than the events already applied", async () => {
    const layer = await startDataLayer(
      { interaction: { listPending: () => create(ListPendingResponseSchema, { requests: [pending("old")], sequence: 3n }) } },
      interactionTopic(snapshotOf("inc-A", 5, "a")),
    );
    await until(() => requestIds(layer).join() === "a");
    await layer.data.interactions.listPending();
    expect(requestIds(layer)).toEqual(["a"]);
  });

  it("drops what it holds for a new host incarnation instead of merging", async () => {
    const layer = await startDataLayer({}, interactionTopic(snapshotOf("inc-A", 90, "a", "b")));
    await until(() => requestIds(layer).join() === "a,b");

    layer.incarnation = "inc-B";
    layer.feeds.initial = interactionTopic(snapshotOf("inc-B", 2, "x"));
    await layer.restartHost();

    await until(() => requestIds(layer).join() === "x");
    expect(layer.data.store.getState().interactions.incarnation).toBe("inc-B");
  });

  it("replaces its state when the topic resyncs", async () => {
    const layer = await startDataLayer({}, interactionTopic(snapshotOf("inc-A", 5, "a")));
    await until(() => requestIds(layer).join() === "a");

    layer.feeds.initial = interactionTopic(snapshotOf("inc-A", 20, "z"));
    layer.feeds.resync("interaction");
    await until(() => requestIds(layer).join() === "z");
  });
});

describe("answering", () => {
  const answerHost = (answer: (request: AnswerRequest) => unknown) => ({
    listPending: () => create(ListPendingResponseSchema, { requests: [pending("a"), pending("b")], sequence: 4n }),
    answer: (request: AnswerRequest) => answer(request) as never,
  });

  it("updates every consumer of the shared state at once", async () => {
    const answered: AnswerRequest[] = [];
    const layer = await startDataLayer({
      interaction: answerHost((request) => {
        answered.push(request);
        return create(AnswerResponseSchema, { requestId: request.requestId, outcome: request.outcome });
      }),
    });
    await layer.data.interactions.listPending();

    // Two views read the same state: the inbox and a transcript approval card.
    const inbox: string[][] = [];
    const card: string[][] = [];
    layer.data.store.subscribe((s) => inbox.push(s.interactions.items.map((r) => r.requestId)));
    layer.data.store.subscribe((s) => card.push(s.interactions.items.filter((r) => r.requestId === "a").map((r) => r.requestId)));

    const result = await layer.data.interactions.answer({ requestId: "a", incarnation: "inc-A", outcome: "allowed_once" });

    expect(result).toEqual({ requestId: "a", outcome: "allowed_once" });
    expect(answered).toHaveLength(1);
    expect(answered[0]).toMatchObject({ requestId: "a", incarnation: "inc-A", outcome: "allowed_once" });
    expect(answered[0]?.commandId).not.toBe("");
    expect(inbox.at(-1)).toEqual(["b"]);
    expect(card.at(-1)).toEqual([]);

    // The resolved event the host publishes next finds it gone and changes nothing.
    layer.feeds.push("interaction", eventMessage(5, "resolved", jsonBytes({ request_id: "a", outcome: "allowed_once" })));
    expect(requestIds(layer)).toEqual(["b"]);
  });

  it("sends a command id per answer, the option and the question answers, and zeroes a secret value", async () => {
    const seen: AnswerRequest[] = [];
    const layer = await startDataLayer({
      interaction: answerHost((request) => {
        seen.push(request);
        return create(AnswerResponseSchema, { requestId: request.requestId, outcome: "answered" });
      }),
    });
    await layer.data.interactions.listPending();
    const secret = new TextEncoder().encode("hunter2");

    await layer.data.interactions.answer({
      requestId: "a",
      incarnation: "inc-A",
      outcome: "answered",
      optionId: "yes",
      answers: [{ questionId: "q1", optionIds: ["o1"], text: "note", secretValue: secret, saveSecretName: "token" }],
    });
    await layer.data.interactions.answer({ requestId: "b", incarnation: "inc-A", outcome: "denied", text: "no" });

    expect(seen[0]).toMatchObject({ optionId: "yes", answers: [{ questionId: "q1", optionIds: ["o1"], text: "note", saveSecretName: "token" }] });
    expect(new TextDecoder().decode(seen[0]?.answers[0]?.secretValue)).toBe("hunter2");
    expect(secret.every((byte) => byte === 0)).toBe(true);
    expect(seen[0]?.commandId).not.toBe(seen[1]?.commandId);
    expect(seen[1]).toMatchObject({ outcome: "denied", text: "no" });
  });

  it.each([
    ["the interaction request does not exist or is no longer available", Code.NotFound, "interaction.not_found", "expired"],
    ["the interaction request has already been answered", Code.FailedPrecondition, "interaction.already_answered", "already_answered"],
    ["the interaction request belongs to a previous host incarnation", Code.FailedPrecondition, "interaction.stale_incarnation", "stale_incarnation"],
  ] as const)("takes a request out of the shared state when the host says it is gone (%s)", async (message, code, publicCode, kind) => {
    const layer = await startDataLayer({
      interaction: answerHost(() => {
        throw hostError(message, code, publicCode);
      }),
    });
    await layer.data.interactions.listPending();

    const failure = await layer.data.interactions.answer({ requestId: "a", incarnation: "inc-A", outcome: "allowed_once" }).catch((e: unknown) => e);

    expect(failure).toBeInstanceOf(AnswerInteractionError);
    expect(failure).toMatchObject({ kind });
    expect(requestIds(layer)).toEqual(["b"]);
  });

  it("keeps the request pending when the answer failed for another reason", async () => {
    const layer = await startDataLayer({
      interaction: answerHost(() => {
        throw new ConnectError("the host is busy", Code.Unavailable);
      }),
    });
    await layer.data.interactions.listPending();

    const failure = await layer.data.interactions.answer({ requestId: "a", incarnation: "inc-A", outcome: "allowed_once" }).catch((e: unknown) => e);

    expect(failure).toMatchObject({ kind: "failed", message: "the host is busy" });
    expect(requestIds(layer)).toEqual(["a", "b"]);
  });
});

describe("classifyAnswerError", () => {
  it.each([
    [hostError("x", Code.FailedPrecondition, "interaction.already_answered"), "already_answered"],
    [hostError("x", Code.FailedPrecondition, "interaction.stale_incarnation"), "stale_incarnation"],
    [hostError("x", Code.NotFound, "interaction.not_found"), "expired"],
    [hostError("x", Code.InvalidArgument, "interaction.option_not_offered"), "failed"],
    [hostError("x", Code.ResourceExhausted, "interaction.text_too_large"), "failed"],
  ] as const)("maps the public code of %#", (error, kind) => {
    expect(classifyAnswerError(error).kind).toBe(kind);
  });

  it("falls back to the Connect code only, and never reads the message", () => {
    expect(classifyAnswerError(new ConnectError("gone", Code.NotFound)).kind).toBe("expired");
    // The old texts of the two precondition failures mean nothing without the code.
    expect(classifyAnswerError(new ConnectError("the interaction request has already been answered", Code.FailedPrecondition)).kind).toBe("failed");
    expect(classifyAnswerError(new ConnectError("belongs to a previous incarnation", Code.FailedPrecondition)).kind).toBe("failed");
    expect(classifyAnswerError(new Error("already been answered")).kind).toBe("failed");
  });

  it("trusts the public code over the Connect code", () => {
    expect(classifyAnswerError(hostError("x", Code.Unknown, "interaction.already_answered")).kind).toBe("already_answered");
  });
});
