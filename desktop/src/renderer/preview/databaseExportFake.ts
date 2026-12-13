// The database export on the preview host (`?database-preview=1`, FUG-306). The browser has no main process and no disk, so a spec
// stands in for both through functions it exposes on `window.__exportFake`: `choose` is the save dialog plus the host's grant, and
// `write` is ExportResult. The page only ever sees what the real one sees: a token from the dialog and an ExportResult that carries it.
// Without a spec's functions the dialog is canceled and an export fails, so no scene writes anything by accident.

import { create } from "@bufbuild/protobuf";
import { Code, ConnectError, type ServiceImpl } from "@connectrpc/connect";
import type { DatabaseService } from "../../gen/fugue/database/v1/database_pb";
import { ExportResultResponseSchema, OpenSessionResponseSchema } from "../../gen/fugue/database/v1/query_pb";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";
import type { ExportChooseRequest, ExportChooseResult } from "../../shared/databaseExport";

export interface ExportFakeHooks {
  choose(request: ExportChooseRequest): Promise<ExportChooseResult>;
  write(request: {
    token: string;
    path: string;
    sql: string;
    format: number;
    overwrite: boolean;
    omitHeader: boolean;
    schema: string;
    table: string;
  }): Promise<{ ok: true; rows: number; bytes: number } | { ok: false; code: string }>;
  aborted(): Promise<void>;
}

export interface ExportPreviewRecord {
  readonly sessionsOpened: string[];
  readonly sessionsClosed: string[];
  readonly dialogs: ExportChooseRequest[];
}

const hooks = () => (globalThis as unknown as { __exportFake?: ExportFakeHooks }).__exportFake;

/** The page's `window.fugue.databaseExport`: what the preload offers. */
export function fakeDatabaseExportBridge(record: ExportPreviewRecord) {
  return {
    chooseFile: async (request: ExportChooseRequest): Promise<ExportChooseResult> => {
      record.dialogs.push({ sessionId: request.sessionId, workspaceId: request.workspaceId, format: request.format });
      return (await hooks()?.choose(request)) ?? { status: "canceled" };
    },
  };
}

export function exportFakeHandlers(record: ExportPreviewRecord): Pick<ServiceImpl<typeof DatabaseService>, "openSession" | "closeSession" | "exportResult"> {
  let sequence = 0;
  return {
    openSession: (req) => {
      record.sessionsOpened.push(req.connectionId);
      return create(OpenSessionResponseSchema, { sessionId: `sess-${++sequence}` });
    },
    closeSession: (req) => {
      record.sessionsClosed.push(req.sessionId);
      return {};
    },
    exportResult: async (req, ctx) => {
      const h = hooks();
      if (!h) throw new ConnectError("no export fake", Code.Unavailable, undefined, [{ desc: ErrorDetailSchema, value: { code: "host.unavailable" } }]);
      ctx.signal.addEventListener("abort", () => void h.aborted(), { once: true });
      const out = await h.write({
        token: req.grantToken,
        path: req.path,
        sql: req.sql,
        format: req.format,
        overwrite: req.overwrite,
        omitHeader: req.omitHeader,
        schema: req.schema,
        table: req.table,
      });
      if (!out.ok) throw new ConnectError("refused", Code.PermissionDenied, undefined, [{ desc: ErrorDetailSchema, value: { code: out.code } }]);
      return create(ExportResultResponseSchema, { rows: BigInt(out.rows), bytes: BigInt(out.bytes) });
    },
  };
}
