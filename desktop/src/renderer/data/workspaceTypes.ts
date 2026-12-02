// Plain data for the workspace dialogs and the settings screen (FUG-148):
// a workspace as the host's detail read returns it, its effective config,
// and the typed failure every workspace call rejects with. No protobuf types
// leave this layer.

export type RootAccess = "rw" | "ro";

export interface RootDetailVM {
  readonly name: string;
  readonly path: string;
  readonly access: RootAccess;
  readonly missing: boolean;
}

export interface PolicyDiffVM {
  readonly key: string;
  readonly oldValue: string;
  readonly newValue: string;
}

export interface ConfigErrorVM {
  readonly key: string;
  readonly line: number;
  readonly column: number;
}

export interface WorkspaceDetailVM {
  readonly id: string;
  readonly name: string;
  readonly roots: readonly RootDetailVM[];
  /** The workspace config as the host stores it (UTF-8 text). */
  readonly rawToml: string;
  /** The compare-and-swap token every change to this workspace carries. */
  readonly configHash: string;
  readonly pendingPolicyConfirmation: boolean;
  readonly policyDiff: readonly PolicyDiffVM[];
  /** Set when the stored config does not load; null when it is fine. */
  readonly configError: ConfigErrorVM | null;
}

export interface EffectiveConfigVM {
  readonly values: Readonly<Record<string, unknown>>;
  /** The tier (1 default, 2 global, 3 workspace, 4 session) each dotted key came from. */
  readonly provenance: Readonly<Record<string, number>>;
}

export interface ConfigIssueVM {
  readonly key: string;
  readonly line: number;
  readonly column: number;
  readonly message: string;
}

export interface PutRootInput {
  readonly name: string;
  readonly path: string;
  readonly access: RootAccess;
}

export interface UpdateRootInput {
  readonly name: string;
  readonly newName: string;
  /** Always the root's own path: a path never changes through an update. */
  readonly path: string;
  readonly access: RootAccess;
}

export type WorkspaceFailureKind =
  /** The expected hash is not the stored one: the workspace changed elsewhere. */
  | "config_changed"
  /** The host refused the TOML. */
  | "config_invalid"
  /** The rename patch would have changed more than the name. */
  | "name_patch"
  | "unavailable"
  | "failed";

/**
 * A failed workspace call. `kind` comes from the host's public code and the
 * Connect code only; `message` is the host's own text with its code prefix cut
 * off, safe to show on the row that failed.
 */
export class WorkspaceFailure extends Error {
  constructor(
    readonly kind: WorkspaceFailureKind,
    message: string,
    readonly publicCode: string | undefined = undefined,
  ) {
    super(message);
    this.name = "WorkspaceFailure";
  }
}
