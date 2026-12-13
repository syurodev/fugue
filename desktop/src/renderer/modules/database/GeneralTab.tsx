// The General tab (FUG-291): name and color, the driver, how the server is named (fields or a URL), sign-in, the database, a comment, the
// environment label and the prod write warning. What shows follows the driver's engine spec (engines/): a field the engine has no use for is not
// drawn. The password is write-only: it starts empty, the host never sends one back, and Save clears it.

import { Trash2 } from "lucide-react";
import { type ReactNode, useState } from "react";
import { Button, ChoiceField, ComboboxField, cn, Select, Switch, Textarea, TextField, ToggleGroup, ToggleGroupItem } from "../../../kit";
import { type DbAuthVM, type DbParsedUrlVM, type DbSaveModeVM, hasHiddenCharacters, useDbDatabases, visibleText } from "../../data";

import { type AgentFill, agentMark } from "./agentFill";
import { useEngines } from "./engines";
import { CONNECTION_COLORS, ENV_PRESETS, isProdLike } from "./model/databaseLabels";
import { DB_SAVE_MODE_LABEL, type DbConnType, type DbDraft, type DbDraftErrors, type DbDraftPatch, MAX_COMMENT } from "./model/databaseModel";
import { UrlField } from "./UrlField";

export interface GeneralTabProps {
  readonly draft: DbDraft;
  readonly patch: (patch: DbDraftPatch) => void;
  readonly onUrlParsed: (parsed: DbParsedUrlVM) => void;
  readonly errors: DbDraftErrors;
  readonly showErrors: boolean;
  readonly disabled: boolean;
  readonly workspaceName: string;
  /** What an agent filled in this form, for the markers (FUG-307). */
  readonly fill?: AgentFill | undefined;
  /** Under the password: where it will go, when an agent opened this form. */
  readonly secretNote?: ReactNode;
}

const SAVE_MODES: readonly DbSaveModeVM[] = ["forever", "until_restart", "never"];
const AUTH_LABEL: Readonly<Record<DbAuthVM, string>> = { user_password: "User & Password", none: "No auth" };
const CUSTOM = "__custom__";
/** Agents read through this connection's user (database.mdx §4, §9); the limits Fugue adds are a second wall, not the first. */
const AGENT_ROLE_HINT = "Agents read through this user. Give it a read-only database role.";
const PASSWORD_HELPER: Readonly<Record<DbSaveModeVM, string>> = {
  forever: "Kept encrypted in the vault.",
  until_restart: "Kept in memory until the host restarts or the vault locks.",
  never: "Never kept. Fugue asks each time you connect.",
};

function ColorPicker({ value, onChange, disabled }: { readonly value: string; readonly onChange: (hex: string) => void; readonly disabled: boolean }) {
  const choices = [{ hex: "", name: "No color", swatch: "" }, ...CONNECTION_COLORS];
  return (
    <fieldset className="m-0 flex min-w-0 flex-col gap-xs border-0 p-0" data-part="db-colors">
      <legend className="p-0 pb-xs text-label text-fg">Color</legend>
      <ToggleGroup
        value={[value]}
        // One color is always chosen; "No color" is a choice of its own.
        onValueChange={(next) => {
          const chosen = next[0];
          if (chosen !== undefined) onChange(chosen);
        }}
        disabled={disabled}
        spacing={2}
        aria-label="Color"
        className="flex-wrap gap-sm"
      >
        {choices.map((c) => (
          <ToggleGroupItem
            key={c.hex}
            value={c.hex}
            aria-label={c.name}
            className="size-7 min-w-7 rounded-full p-0 data-[pressed]:bg-transparent hover:bg-transparent"
          >
            <span
              aria-hidden
              className={cn(
                "size-5 rounded-full",
                c.swatch,
                // No color: an outline that reads against both themes.
                c.hex === "" && "border-[length:var(--hairline-medium)] border-border bg-canvas-bg",
                value === c.hex && "ring-2 ring-fg ring-offset-2 ring-offset-canvas-bg",
              )}
            />
          </ToggleGroupItem>
        ))}
      </ToggleGroup>
    </fieldset>
  );
}

function EnvironmentRow({
  draft,
  patch,
  error,
  disabled,
}: {
  readonly draft: DbDraft;
  readonly patch: GeneralTabProps["patch"];
  readonly error?: string;
  readonly disabled: boolean;
}) {
  const preset = (ENV_PRESETS as readonly string[]).includes(draft.envLabel);
  // "Custom…" is a choice of its own: it starts with an empty input, and a stored label that is not a preset is custom from the start.
  const [custom, setCustom] = useState(draft.envLabel !== "" && !preset);
  const value = custom ? CUSTOM : draft.envLabel === "" ? null : draft.envLabel;
  return (
    <div data-part="db-env-row" className="flex flex-col gap-md">
      <div className="grid grid-cols-[minmax(0,1fr)_auto] items-end gap-lg">
        <Select
          label="Environment label"
          required
          block
          alignItemWithTrigger={false}
          value={value}
          placeholder="Choose a label"
          onValueChange={(next) => {
            if (next === null) return;
            setCustom(next === CUSTOM);
            patch({ envLabel: next === CUSTOM ? "" : next });
          }}
          options={[...ENV_PRESETS.map((e) => ({ value: e, label: e })), { value: CUSTOM, label: "Custom…" }]}
          error={error}
          disabled={disabled}
        />
        <div className="flex h-[var(--control-md)] items-center">
          <Switch
            label="Warn before writes on prod"
            checked={draft.warnBeforeProdWrites}
            onCheckedChange={(warnBeforeProdWrites) => patch({ warnBeforeProdWrites })}
            disabled={disabled}
          />
        </div>
      </div>
      {custom ? (
        <TextField
          label="Custom label"
          value={draft.envLabel}
          onValueChange={(envLabel) => patch({ envLabel })}
          helper="Any label other than dev, uat or stg is treated like prod."
          disabled={disabled}
        />
      ) : null}
      {draft.envLabel !== "" && isProdLike(draft.envLabel) ? (
        <p className="m-0 text-small text-fg-muted" data-part="db-env-note">
          This label is treated like prod: writes ask first, and an agent cannot write.
        </p>
      ) : null}
    </div>
  );
}

export function GeneralTab({ draft, patch, onUrlParsed, errors, showErrors, disabled, workspaceName, fill, secretNote }: GeneralTabProps) {
  const engines = useEngines();
  const spec = engines.get(draft.engine);
  const err = (key: keyof DbDraftErrors) => (showErrors ? errors[key] : undefined);
  const saved = draft.id !== "";
  // The database list needs a saved connection (the host reads it with the stored settings and password), and is read when the list opens.
  const [listOpened, setListOpened] = useState(false);
  const dbs = useDbDatabases(draft.id, draft.workspaceId, saved && spec.listsDatabases && listOpened);
  const usesPassword = draft.auth === "user_password";
  const hasUrl = spec.urlSchemes.length > 0;
  const hiddenInName = hasHiddenCharacters(draft.database);

  return (
    <div data-part="db-general" className="flex flex-col gap-lg">
      <div className="grid grid-cols-1 gap-lg @[560px]:grid-cols-2">
        <TextField
          label="Name"
          labelAdornment={agentMark(fill, "name")}
          value={draft.name}
          onValueChange={(name) => patch({ name })}
          error={err("name")}
          disabled={disabled}
          placeholder="Orders (staging)"
        />
        <ColorPicker value={draft.color} onChange={(color) => patch({ color })} disabled={disabled} />
      </div>

      <div className="grid grid-cols-1 items-end gap-lg @[560px]:grid-cols-2">
        <Select
          label="Driver"
          labelAdornment={agentMark(fill, "engine")}
          block
          alignItemWithTrigger={false}
          value={draft.engine}
          onValueChange={(next) => next && patch({ engine: next })}
          options={engines.list.map((e) => ({ value: e.id, label: e.label }))}
          disabled={disabled}
        />
        {hasUrl ? (
          <ChoiceField<DbConnType>
            label="Connection type"
            value={draft.connType}
            onChange={(connType) => patch({ connType })}
            disabled={disabled}
            options={[
              { value: "default", label: "Default" },
              { value: "url", label: "URL only" },
            ]}
          />
        ) : null}
      </div>

      {hasUrl ? (
        <UrlField
          shown={draft.url}
          disabled={disabled}
          onParsed={onUrlParsed}
          passwordHeld={draft.pendingId !== ""}
          passwordDropped={draft.pendingDropped}
          placeholder={spec.urlPlaceholder}
        />
      ) : null}

      {draft.connType === "default" || !hasUrl ? (
        <div className="grid grid-cols-[minmax(0,1fr)_112px] gap-md">
          <TextField
            label="Host"
            labelAdornment={agentMark(fill, "host")}
            value={draft.host}
            onValueChange={(host) => patch({ host })}
            error={err("host")}
            disabled={disabled}
            placeholder="db.example.internal"
          />
          <TextField
            label="Port"
            labelAdornment={agentMark(fill, "port", true)}
            variant="number"
            value={draft.port}
            onValueChange={(port) => patch({ port })}
            error={err("port")}
            disabled={disabled}
          />
        </div>
      ) : (
        <p data-part="db-url-summary" className="m-0 text-small text-fg-muted">
          {draft.host === ""
            ? "Paste a URL above: the host and port are read from it."
            : `Server ${draft.host}:${draft.port}. Switch to Default to edit the host and port.`}
        </p>
      )}
      {err("host") && draft.connType === "url" && hasUrl ? <span className="text-small text-status-danger">{err("host")}</span> : null}

      {spec.authKinds.length > 1 ? (
        <ChoiceField<DbAuthVM>
          label="Authentication"
          labelAdornment={agentMark(fill, "auth")}
          value={draft.auth}
          onChange={(auth) => patch({ auth })}
          disabled={disabled}
          options={spec.authKinds.map((a) => ({ value: a, label: AUTH_LABEL[a] }))}
        />
      ) : null}

      {usesPassword ? (
        <div className="flex flex-col gap-md">
          <div className="grid grid-cols-1 gap-lg @[560px]:grid-cols-2">
            {spec.hasUser ? (
              <TextField
                label="User"
                labelAdornment={agentMark(fill, "user")}
                value={draft.user}
                onValueChange={(user) => patch({ user })}
                error={err("user")}
                helper={AGENT_ROLE_HINT}
                disabled={disabled}
                placeholder="app_readonly"
              />
            ) : null}
            <TextField
              label="Password"
              variant="secret"
              noReveal
              value={draft.password}
              onValueChange={(password) => patch({ password })}
              placeholder={
                draft.pendingId !== ""
                  ? "Held from the URL"
                  : draft.hasPassword && !draft.clearPassword
                    ? "Stored. Type to replace."
                    : fill
                      ? "Type the password"
                      : "Enter the password"
              }
              helper={PASSWORD_HELPER[draft.saveMode]}
              disabled={disabled}
            />
          </div>
          {secretNote}
          <div className="grid grid-cols-1 items-end gap-lg @[560px]:grid-cols-2">
            <Select
              label="Save password"
              labelAdornment={agentMark(fill, "save_mode")}
              block
              value={draft.saveMode}
              onValueChange={(next) => next && patch({ saveMode: next as DbSaveModeVM })}
              options={SAVE_MODES.map((m) => ({ value: m, label: DB_SAVE_MODE_LABEL[m] }))}
              disabled={disabled}
            />
            {saved && draft.hasPassword ? (
              <div className="flex h-[var(--control-md)] items-center gap-sm">
                <Button
                  size="xs"
                  variant="ghost"
                  aria-pressed={draft.clearPassword}
                  disabled={disabled}
                  icon={<Trash2 className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
                  onClick={() => patch({ clearPassword: !draft.clearPassword, password: "" })}
                >
                  {draft.clearPassword ? "Keep the stored password" : "Remove the stored password"}
                </Button>
              </div>
            ) : null}
          </div>
        </div>
      ) : null}

      {spec.listsDatabases ? (
        <ComboboxField
          label={spec.databaseLabel}
          labelAdornment={agentMark(fill, "database")}
          options={dbs.databases.map((n) => ({ value: n, label: visibleText(n) }))}
          value={draft.database}
          onValueChange={(database) => patch({ database })}
          onOpenChange={(open) => open && setListOpened(true)}
          placeholder={saved ? "Type a name, or pick one" : "Type a name"}
          helper={
            hiddenInName
              ? "This name contains hidden characters. The list shows them as <U+XXXX>."
              : dbs.error
                ? "The list could not be read. Type the name."
                : saved
                  ? dbs.isLoading
                    ? `Reading the ${spec.databaseLabel.toLowerCase()}s this user can open…`
                    : "Listed from the server when you open the list. Typing a name that is not listed is allowed."
                  : "Save the connection to list what the server has."
          }
          emptyText="Nothing listed"
          disabled={disabled}
        />
      ) : (
        <TextField
          label={spec.databaseLabel}
          labelAdornment={agentMark(fill, "database")}
          value={draft.database}
          onValueChange={(database) => patch({ database })}
          disabled={disabled}
        />
      )}

      <div className="flex flex-col gap-xs">
        <label htmlFor="db-comment" className="text-label text-fg select-none">
          Comment
          {agentMark(fill, "comment")}
        </label>
        <Textarea
          id="db-comment"
          value={draft.comment}
          maxLength={MAX_COMMENT}
          disabled={disabled}
          rows={2}
          onChange={(event) => patch({ comment: event.target.value })}
          className="min-h-[var(--control-lg)] rounded-md border-0 bg-fill-soft px-lg py-sm text-body text-fg"
        />
      </div>

      <EnvironmentRow draft={draft} patch={patch} error={err("envLabel")} disabled={disabled} />

      {saved ? null : (
        <ChoiceField<"global" | "workspace">
          label="Scope"
          labelAdornment={agentMark(fill, "scope")}
          value={draft.scope}
          onChange={(scope) => patch({ scope })}
          disabled={disabled}
          options={[
            { value: "global", label: "Global" },
            { value: "workspace", label: workspaceName === "" ? "Workspace" : `Workspace · ${workspaceName}` },
          ]}
        />
      )}
    </div>
  );
}
