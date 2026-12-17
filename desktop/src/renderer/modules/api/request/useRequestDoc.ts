// One request file open in the editor (FUG-352): read it, hold the edits, write them with the stamp and say what a conflict leaves to
// choose (api-client.mdx §15, the same two choices as the file editor: reload, or keep mine and then overwrite).

import { useCallback, useEffect, useRef, useState } from "react";
import { type ApiFailure, type ApiRequestDocVM, type ApiRequestDraftVM, classifyApiError, useHostData } from "../../../data";
import type { ApiScope } from "../useApiScope";
import { sameDraft } from "./model/draftOps";

export type DocStatus = "loading" | "ready" | "failed";

export interface RequestDocState {
  readonly status: DocStatus;
  readonly loadFailure: ApiFailure | null;
  /** The edits; the last saved draft until the user changes something. */
  readonly draft: ApiRequestDraftVM | null;
  readonly dirty: boolean;
  readonly saving: boolean;
  readonly saveFailure: ApiFailure | null;
  /** The file changed on disk since it was read: the user has to choose. `keptMine` is the choice to overwrite it. */
  readonly conflict: { readonly keptMine: boolean; readonly again: boolean } | null;
  edit(update: (draft: ApiRequestDraftVM) => ApiRequestDraftVM): void;
  save(): Promise<boolean>;
  reload(): Promise<void>;
  keepMine(): Promise<void>;
  retryLoad(): void;
}

export function useRequestDoc(scope: ApiScope, path: string): RequestDocState {
  const { apiClient } = useHostData();
  const [doc, setDoc] = useState<ApiRequestDocVM | null>(null);
  const [draft, setDraft] = useState<ApiRequestDraftVM | null>(null);
  const [status, setStatus] = useState<DocStatus>("loading");
  const [loadFailure, setLoadFailure] = useState<ApiFailure | null>(null);
  const [saving, setSaving] = useState(false);
  const [saveFailure, setSaveFailure] = useState<ApiFailure | null>(null);
  const [conflict, setConflict] = useState<{ keptMine: boolean; again: boolean } | null>(null);
  const reads = useRef(0);
  const latest = useRef({ doc, draft, saving: false });
  latest.current = { doc, draft, saving: latest.current.saving };

  const { workspaceId, rootName } = scope;
  // The latest read wins: a slower answer to an older one (another file, or a Reload asked twice) is dropped.
  const load = useCallback(() => {
    if (workspaceId === "" || rootName === "") return;
    const mine = ++reads.current;
    setStatus("loading");
    apiClient
      .getRequestDoc(workspaceId, rootName, path)
      .then((read) => {
        if (reads.current !== mine) return;
        setDoc(read);
        setDraft(read.draft);
        setStatus("ready");
      })
      .catch((error: unknown) => {
        if (reads.current !== mine) return;
        setLoadFailure(classifyApiError(error));
        setStatus("failed");
      });
  }, [apiClient, workspaceId, rootName, path]);

  useEffect(() => {
    load();
    return () => {
      reads.current++;
    };
  }, [load]);

  const edit = useCallback((update: (d: ApiRequestDraftVM) => ApiRequestDraftVM) => {
    setDraft((d) => (d ? update(d) : d));
    setSaveFailure(null);
  }, []);

  const save = useCallback(async (): Promise<boolean> => {
    const { doc: base, draft: edits } = latest.current;
    if (!base || !edits || latest.current.saving) return false;
    latest.current.saving = true;
    setSaving(true);
    setSaveFailure(null);
    try {
      const written = await apiClient.saveRequestDoc(workspaceId, rootName, path, base.version, edits);
      setDoc(written);
      setConflict(null);
      return true;
    } catch (error) {
      const failure = classifyApiError(error);
      if (failure.kind === "conflict") setConflict((c) => ({ keptMine: false, again: c?.keptMine ?? false }));
      else setSaveFailure(failure);
      return false;
    } finally {
      latest.current.saving = false;
      setSaving(false);
    }
  }, [apiClient, workspaceId, rootName, path]);

  const reload = useCallback(async () => {
    setConflict(null);
    load();
  }, [load]);

  const keepMine = useCallback(async () => {
    try {
      // The file as it is now: its stamp is what the next write carries, so the write replaces the file on purpose.
      const current = await apiClient.getRequestDoc(workspaceId, rootName, path);
      setDoc(current);
      setConflict({ keptMine: true, again: false });
    } catch (error) {
      setSaveFailure(classifyApiError(error));
    }
  }, [apiClient, workspaceId, rootName, path]);

  return {
    status,
    loadFailure,
    draft,
    dirty: doc !== null && draft !== null && !sameDraft(doc.draft, draft),
    saving,
    saveFailure,
    conflict,
    edit,
    save,
    reload,
    keepMine,
    retryLoad: load,
  };
}
