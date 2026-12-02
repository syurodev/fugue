// The interaction reads and writes: ListPending feeds the shared state and
// Answer removes the answered request from it, so the inbox and the
// transcript's approval cards, which read that state, change together.

import { type Client, Code, ConnectError } from "@connectrpc/connect";
import type { InteractionService } from "../../gen/fugue/interaction/v1/interaction_pb";
import { publicCodeOf } from "../rpc/errorDetails";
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

// The host's public codes (internal/app mapOwnerError) for a request that can
// no longer be answered.
const CODE_NOT_FOUND = "interaction.not_found";
const CODE_ALREADY_ANSWERED = "interaction.already_answered";
const CODE_STALE_INCARNATION = "interaction.stale_incarnation";

/**
 * Reads why an answer failed from the host's public error code (the
 * ErrorDetail the port forwards). Without a usable detail only the Connect
 * code is read, and only for a request that does not exist; the message text
 * is never consulted.
 */
export function classifyAnswerError(error: unknown): AnswerInteractionError {
  const failure = ConnectError.from(error);
  const message = failure.rawMessage;
  switch (publicCodeOf(failure)) {
    case CODE_ALREADY_ANSWERED:
      return new AnswerInteractionError("already_answered", message);
    case CODE_STALE_INCARNATION:
      return new AnswerInteractionError("stale_incarnation", message);
    case CODE_NOT_FOUND:
      return new AnswerInteractionError("expired", message);
  }
  if (failure.code === Code.NotFound) return new AnswerInteractionError("expired", message);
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
