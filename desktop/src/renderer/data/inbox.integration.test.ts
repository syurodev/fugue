import { create } from "@bufbuild/protobuf";
import { Code, ConnectError } from "@connectrpc/connect";
import { describe, expect, it } from "vitest";
import { type AnswerRequest, AnswerResponseSchema, ListPendingResponseSchema } from "../../gen/fugue/interaction/v1/interaction_pb";
import { hostError } from "../../testing/fakeHost";
import { until } from "../../testing/harness";
import { jsonBytes, pending, pendingJson, pendingObject } from "./testing/dataFixtures";
import { eventMessage, snapshotMessage, startDataLayer } from "./testing/dataHarness";

const snapshotOf = (incarnation: string, sequence: number, requests: readonly Record<string, unknown>[]) =>
  snapshotMessage(sequence, incarnation, jsonBytes(requests));

const interactionTopic = (message: ReturnType<typeof snapshotOf>) => (request: { topic: string }) => (request.topic === "interaction" ? [message] : []);

describe("inbox fake host integration", () => {
  it("tracks requested/resolved events in arrival order and filters out requests from other incarnations", async () => {
    const layer = await startDataLayer(
      {},
      interactionTopic(
        snapshotOf("inc-A", 1, [
          pendingObject("r1", { session_id: "s1", tool: "bash" }),
          pendingObject("stale-other-inc", { incarnation: "inc-OLD", session_id: "s9" }),
        ]),
      ),
    );
    await until(() => layer.data.store.getState().interactions.items.length === 1);
    expect(layer.data.store.getState().interactions.items.map((r) => r.requestId)).toEqual(["r1"]);

    // Live requested events: matching incarnation appended in arrival order, wrong incarnation ignored.
    layer.feeds.push("interaction", eventMessage(2, "requested", pendingJson("r2", { session_id: "s2", kind: "question" })));
    layer.feeds.push("interaction", eventMessage(3, "requested", pendingJson("r-wrong-inc", { incarnation: "inc-B", session_id: "s3" })));
    layer.feeds.push("interaction", eventMessage(4, "requested", pendingJson("r3", { session_id: "s1", tool: "fugue_team_propose", kind: "question" })));
    await until(() => layer.data.store.getState().interactions.items.length === 3);
    expect(layer.data.store.getState().interactions.items.map((r) => r.requestId)).toEqual(["r1", "r2", "r3"]);

    layer.feeds.push("interaction", eventMessage(5, "resolved", jsonBytes({ request_id: "r2", outcome: "answered" })));
    await until(() => layer.data.store.getState().interactions.items.length === 2);
    expect(layer.data.store.getState().interactions.items.map((r) => r.requestId)).toEqual(["r1", "r3"]);
  });

  it("answers confirm, select, question, and secret question (zeroing secret bytes after send)", async () => {
    const recorded: AnswerRequest[] = [];
    const layer = await startDataLayer({
      interaction: {
        listPending: () =>
          create(ListPendingResponseSchema, {
            sequence: 10n,
            requests: [
              pending("c1", { kind: "confirm", offeredOutcomes: ["allowed_once", "allowed_session", "denied"] }),
              pending("s1", { kind: "select", options: [{ id: "opt-a", label: "Option A", description: "" }] }),
              pending("q1", {
                kind: "question",
                questions: [
                  { questionId: "q-text", prompt: "Why?", allowText: true, multiSelect: false, secret: false, options: [] },
                  { questionId: "q-sec", prompt: "API key", allowText: false, multiSelect: false, secret: true, options: [] },
                ],
              }),
              pending("q2", {
                kind: "question",
                questions: [{ questionId: "q-store", prompt: "Token", allowText: false, multiSelect: false, secret: true, options: [] }],
              }),
            ],
          }),
        answer: (req) => {
          recorded.push(req);
          return create(AnswerResponseSchema, { requestId: req.requestId, outcome: req.outcome });
        },
      },
    });
    await layer.data.interactions.listPending();

    await layer.data.interactions.answer({ requestId: "c1", incarnation: "inc-A", outcome: "allowed_session" });
    await layer.data.interactions.answer({ requestId: "s1", incarnation: "inc-A", outcome: "allowed_once", optionId: "opt-a" });

    const secretBytes = new TextEncoder().encode("super-secret-token");
    await layer.data.interactions.answer({
      requestId: "q1",
      incarnation: "inc-A",
      outcome: "answered",
      answers: [
        { questionId: "q-text", optionIds: [], text: "deploy fix" },
        {
          questionId: "q-sec",
          secretValue: secretBytes,
          saveSecretName: "DEPLOY_TOKEN",
          saveScopeKind: "workspace",
          saveScopeId: "ws-1",
        },
      ],
    });
    expect(secretBytes.every((b) => b === 0)).toBe(true);

    await layer.data.interactions.answer({
      requestId: "q2",
      incarnation: "inc-A",
      outcome: "answered",
      answers: [{ questionId: "q-store", secretId: "sec-123" }],
    });

    expect(recorded.map((r) => [r.requestId, r.outcome])).toEqual([
      ["c1", "allowed_session"],
      ["s1", "allowed_once"],
      ["q1", "answered"],
      ["q2", "answered"],
    ]);
    expect(recorded[1]?.optionId).toBe("opt-a");
    expect(recorded[2]?.answers[0]).toMatchObject({ questionId: "q-text", text: "deploy fix" });
    expect(recorded[2]?.answers[1]).toMatchObject({
      questionId: "q-sec",
      saveSecretName: "DEPLOY_TOKEN",
      saveScopeKind: "workspace",
      saveScopeId: "ws-1",
    });
    expect(new TextDecoder().decode(recorded[2]?.answers[1]?.secretValue)).toBe("super-secret-token");
    expect(recorded[3]?.answers[0]).toMatchObject({ questionId: "q-store", secretId: "sec-123" });
    expect(layer.data.store.getState().interactions.items).toEqual([]);
  });

  it("handles every Answer error kind (already_answered, expired, stale_incarnation, failed) and zeroes secret bytes on failure", async () => {
    let listCount = 0;
    let mode: "already" | "expired" | "stale" | "failed" = "already";
    const layer = await startDataLayer({
      interaction: {
        listPending: () => {
          listCount++;
          return create(ListPendingResponseSchema, {
            sequence: BigInt(listCount),
            requests: [pending("r-already"), pending("r-exp"), pending("r-stale"), pending("r-fail")],
          });
        },
        answer: () => {
          if (mode === "already") throw hostError("already answered", Code.FailedPrecondition, "interaction.already_answered");
          if (mode === "expired") throw hostError("not found", Code.NotFound, "interaction.not_found");
          if (mode === "stale") throw hostError("stale", Code.FailedPrecondition, "interaction.stale_incarnation");
          throw new ConnectError("temporary network failure", Code.Unavailable);
        },
      },
    });
    await layer.data.interactions.listPending();

    const errAlready = await layer.data.interactions.answer({ requestId: "r-already", incarnation: "inc-A", outcome: "allowed_once" }).catch((e) => e);
    expect(errAlready.kind).toBe("already_answered");
    expect(layer.data.store.getState().interactions.items.some((r) => r.requestId === "r-already")).toBe(false);

    mode = "expired";
    const errExpired = await layer.data.interactions.answer({ requestId: "r-exp", incarnation: "inc-A", outcome: "denied" }).catch((e) => e);
    expect(errExpired.kind).toBe("expired");
    expect(layer.data.store.getState().interactions.items.some((r) => r.requestId === "r-exp")).toBe(false);

    mode = "stale";
    const errStale = await layer.data.interactions.answer({ requestId: "r-stale", incarnation: "inc-A", outcome: "denied" }).catch((e) => e);
    expect(errStale.kind).toBe("stale_incarnation");
    expect(layer.data.store.getState().interactions.items.some((r) => r.requestId === "r-stale")).toBe(false);

    mode = "failed";
    const secretBytes = new TextEncoder().encode("fail-still-zeroed");
    const errFailed = await layer.data.interactions
      .answer({
        requestId: "r-fail",
        incarnation: "inc-A",
        outcome: "answered",
        answers: [{ questionId: "q1", secretValue: secretBytes }],
      })
      .catch((e) => e);
    expect(errFailed.kind).toBe("failed");
    expect(secretBytes.every((b) => b === 0)).toBe(true);
    expect(layer.data.store.getState().interactions.items.some((r) => r.requestId === "r-fail")).toBe(true);
  });
});
