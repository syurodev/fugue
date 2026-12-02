// The interaction reads and writes: ListPending feeds the shared state and
// Answer removes the answered request from it, so the inbox and the
// transcript's approval cards, which read that state, change together.

import { type Client, Code, ConnectError } from "@connectrpc/connect";
import type { InteractionService } from "../../gen/fugue/interaction/v1/interaction_pb";
import type { LiveStore } from "./liveStore";
import { pendingFromProto } from "./mappers";
import { AnswerInteractionError, type AnswerInteractionInput, type AnswerInteractionResult } from "./types";

export interface InteractionActions {
  /** Reads the pending requests and applies them to the shared state as a snapshot. */
  listPending(): Promise<void>;
  /** Answers one request. Rejects with an `AnswerInteractionError`. */
  answer(input: AnswerInteractionInput): Promise<AnswerInteractionResult>;
}

interface Deps {
  readonly client: Client<typeof InteractionService>;
  readonly store: LiveStore;
  /** Reads the pending requests again, after an answer found the shared state stale. */
  readonly refresh: () => void;
}

/**
 * The error detail (the host's public code) does not cross the renderer's
 * port, so the failure is read from the Connect code and the host's fixed
 * message: not_found is a request that no longer exists, failed_precondition
 * is one already answered or from an earlier host incarnation.
 */
export function classifyAnswerError(error: unknown): AnswerInteractionError {
  const failure = ConnectError.from(error);
  const message = failure.rawMessage;
  if (failure.code === Code.NotFound) return new AnswerInteractionError("expired", message);
  if (failure.code === Code.FailedPrecondition) {
    if (/already been answered/i.test(message)) return new AnswerInteractionError("already_answered", message);
    if (/incarnation/i.test(message)) return new AnswerInteractionError("stale_incarnation", message);
  }
  return new AnswerInteractionError("failed", message);
}

export function createInteractionActions({ client, store, refresh }: Deps): InteractionActions {
  return {
    async listPending() {
      const res = await client.listPending({});
      store.getState().interactionSnapshot("", Number(res.sequence), res.requests.map(pendingFromProto));
    },

    async answer(input) {
      const answers = input.answers ?? [];
      try {
        const res = await client.answer({
          commandId: crypto.randomUUID(),
          incarnation: input.incarnation,
          requestId: input.requestId,
          outcome: input.outcome,
          optionId: input.optionId,
          text: input.text,
          answers: answers.map((a) => ({
            questionId: a.questionId,
            optionIds: a.optionIds ? [...a.optionIds] : [],
            text: a.text ?? "",
            secretId: a.secretId ?? "",
            secretValue: a.secretValue,
            saveSecretName: a.saveSecretName ?? "",
            saveScopeKind: a.saveScopeKind ?? "",
            saveScopeId: a.saveScopeId ?? "",
          })),
        });
        store.getState().interactionRemoved(input.requestId);
        return { requestId: res.requestId, outcome: res.outcome };
      } catch (error) {
        const failure = classifyAnswerError(error);
        if (failure.kind !== "failed") {
          // The request is not pending any more, whoever answered it.
          store.getState().interactionRemoved(input.requestId);
          refresh();
        }
        throw failure;
      } finally {
        for (const a of answers) a.secretValue?.fill(0);
      }
    },
  };
}
