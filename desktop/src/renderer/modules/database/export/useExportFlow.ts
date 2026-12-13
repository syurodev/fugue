// The flow of one export (FUG-306): open a session when the target is a table, show the save dialog (the main process answers with a
// one-time token, never a path), confirm replacing a file that exists, stream to the file, and close what was opened. Aborting the call
// cancels the export on the host, which removes the partial file.

import { useCallback, useEffect, useReducer, useRef } from "react";
import { classifyExportCode, classifyExportError, ExportFailure, type ExportFailureKind, useHostData } from "../../../data";
import {
  type ExportOptions,
  type ExportState,
  type ExportTarget,
  exportReducer,
  exportStatement,
  INITIAL_EXPORT_STATE,
  needsReplaceConfirmation,
  omitHeader,
} from "./exportModel";

export interface ExportFlow {
  readonly state: ExportState;
  /** Shows the save dialog; the export starts at once for a new file, and after the user confirms for one that exists. */
  readonly choose: (options: ExportOptions) => void;
  readonly setReplace: (replace: boolean) => void;
  readonly confirm: (options: ExportOptions) => void;
  /** Stops a running export; the host removes the partial file. */
  readonly cancel: () => void;
  /** Goes back to the options (after a refusal or a finished export). */
  readonly reset: () => void;
}

export function useExportFlow(target: ExportTarget): ExportFlow {
  const data = useHostData();
  const actions = data.databaseExport;
  const [state, dispatch] = useReducer(exportReducer, INITIAL_EXPORT_STATE);
  const stateRef = useRef(state);
  stateRef.current = state;
  const abort = useRef<AbortController | null>(null);
  // The session this flow opened for a table, closed when the flow ends.
  const owned = useRef<string | null>(null);

  const release = useCallback(() => {
    const id = owned.current;
    owned.current = null;
    if (id !== null) void actions.closeSession(id, target.workspaceId).catch(() => undefined);
  }, [actions, target.workspaceId]);

  useEffect(
    () => () => {
      abort.current?.abort();
      release();
    },
    [release],
  );

  const fail = useCallback(
    (kind: ExportFailureKind) => {
      release();
      dispatch({ type: "failed", kind });
    },
    [release],
  );

  const sessionOf = useCallback(async (): Promise<string> => {
    if (target.source.kind === "session") return target.source.sessionId;
    if (owned.current === null) owned.current = await actions.openSession(target.source.connectionId, target.workspaceId);
    return owned.current;
  }, [actions, target]);

  const run = useCallback(
    async (options: ExportOptions, token: string, fileName: string, overwrite: boolean) => {
      dispatch({ type: "start", fileName });
      const ac = new AbortController();
      abort.current = ac;
      try {
        const done = await actions.exportResult(
          {
            sessionId: await sessionOf(),
            workspaceId: target.workspaceId,
            sql: exportStatement(target),
            format: options.format,
            token,
            overwrite,
            omitHeader: omitHeader(options),
            schema: target.schema,
            table: target.table,
          },
          ac.signal,
        );
        release();
        dispatch({ type: "finished", rows: done.rows, bytes: done.bytes });
      } catch (error) {
        fail(classifyExportError(error).kind);
      } finally {
        if (abort.current === ac) abort.current = null;
      }
    },
    [actions, fail, release, sessionOf, target],
  );

  const choose = useCallback(
    (options: ExportOptions) => {
      if (stateRef.current.phase !== "options") return;
      dispatch({ type: "choose" });
      void (async () => {
        try {
          if (!actions.canChoose) throw new ExportFailure("no_dialog");
          const sessionId = await sessionOf();
          const answer = await actions.chooseFile({ sessionId, workspaceId: target.workspaceId, format: options.format });
          switch (answer.status) {
            case "canceled":
              release();
              dispatch({ type: "canceled" });
              return;
            case "refused":
              throw new ExportFailure("failed");
            case "failed":
              throw classifyExportCode(answer.code);
            case "chosen": {
              const grant = { token: answer.token, fileName: answer.fileName, exists: answer.exists, expiresAtMs: answer.expiresAtMs };
              dispatch({ type: "granted", grant });
              // A new file needs no question: the dialog already asked where, and nothing is replaced.
              if (!needsReplaceConfirmation(grant)) await run(options, grant.token, grant.fileName, false);
            }
          }
        } catch (error) {
          fail(classifyExportError(error).kind);
        }
      })();
    },
    [actions, fail, release, run, sessionOf, target.workspaceId],
  );

  const confirm = useCallback(
    (options: ExportOptions) => {
      const current = stateRef.current;
      if (current.phase !== "confirm" || (needsReplaceConfirmation(current.grant) && !current.replace)) return;
      if (Date.now() >= current.grant.expiresAtMs) {
        fail("grant_invalid");
        return;
      }
      void run(options, current.grant.token, current.grant.fileName, current.replace);
    },
    [fail, run],
  );

  return {
    state,
    choose,
    setReplace: useCallback((replace: boolean) => dispatch({ type: "replace", replace }), []),
    confirm,
    cancel: useCallback(() => abort.current?.abort(), []),
    reset: useCallback(() => {
      release();
      dispatch({ type: "reset" });
    }, [release]),
  };
}
