// The SSH/SSL tab (FUG-291): an optional SSH tunnel chosen with the shared SSH configuration picker, and the SSL mode with its
// files. Which SSL controls exist comes from the engine spec. The files are chosen in the operating system's dialog (or typed) and only their paths
// are kept: the renderer never reads them. The client key password is write-only, like the password.

import type { ComponentType } from "react";
import { useState } from "react";
import { Button, FilePathField, Select, Switch, TextField } from "../../../kit";
import type { DbSslModeVM } from "../../data";
import { type AgentFill, agentMark } from "./agentFill";
import { useEngines } from "./engines";
import { type DbDraft, type DbDraftErrors, type DbDraftPatch, defaultSslMode, sslBelowDefault } from "./model/databaseModel";

/** What the form needs of the SSH configuration picker; the registry hands the SSH module's own in (modules do not import each other). */
export interface SshPickerProps {
  readonly value: string;
  readonly onChange: (id: string) => void;
  readonly workspaceId: string;
  /** Offer only global configurations: a global connection cannot depend on a workspace's. */
  readonly onlyGlobal?: boolean;
  readonly label?: string;
  readonly disabled?: boolean;
}

export interface SshSslTabProps {
  readonly draft: DbDraft;
  readonly patch: (patch: DbDraftPatch) => void;
  readonly errors: DbDraftErrors;
  readonly showErrors: boolean;
  readonly disabled: boolean;
  readonly SshPicker: ComponentType<SshPickerProps>;
  /** The file chooser of the preload bridge; absent in a browser without one, where the path is typed. */
  readonly pickFile: (() => Promise<string | null>) | undefined;
  /** What an agent filled in this form, for the markers (FUG-307). */
  readonly fill?: AgentFill | undefined;
}

const SSL_MODE_LABEL: Readonly<Record<DbSslModeVM, string>> = { disable: "Disable", require: "Require", verify_ca: "Verify CA", verify_full: "Verify full" };
const MODE_HELPER: Readonly<Record<DbSslModeVM, string>> = {
  disable: "No encryption. Only for a server on this machine.",
  require: "Encrypts the connection without checking who the server is.",
  verify_ca: "Encrypts and checks the certificate chain against the CA file, or the system's roots.",
  verify_full: "Also checks the server's name. Through a tunnel it checks the database's real host, not 127.0.0.1.",
};

export function SshSslTab({ draft, patch, errors, showErrors, disabled, SshPicker, pickFile, fill }: SshSslTabProps) {
  const engines = useEngines();
  const spec = engines.get(draft.engine);
  const err = (key: keyof DbDraftErrors) => (showErrors ? errors[key] : undefined);
  const [tunnel, setTunnel] = useState(draft.sshConfigId !== "");
  const on = tunnel || draft.sshConfigId !== "";
  const below = sslBelowDefault(draft, engines);
  const modeDefault = defaultSslMode(draft.host, draft.sshConfigId !== "");
  const verifies = draft.sslMode === "verify_ca" || draft.sslMode === "verify_full";

  return (
    <div data-part="db-ssh-ssl" className="flex flex-col gap-xl">
      <section aria-label="SSH tunnel" className="flex flex-col gap-md">
        <div className="flex items-center">
          <Switch
            label="Use SSH tunnel"
            checked={on}
            disabled={disabled}
            onCheckedChange={(next) => {
              setTunnel(next);
              if (!next) patch({ sshConfigId: "" });
            }}
          />
          {agentMark(fill, "ssh_config")}
        </div>
        {on ? (
          <>
            <SshPicker
              value={draft.sshConfigId}
              onChange={(sshConfigId) => patch({ sshConfigId })}
              workspaceId={draft.workspaceId}
              onlyGlobal={draft.scope === "global"}
              disabled={disabled}
            />
            {draft.scope === "global" ? <p className="m-0 text-small text-fg-muted">A global connection can use only a global SSH configuration.</p> : null}
            {err("sshConfig") ? <p className="m-0 text-small text-status-danger">{err("sshConfig")}</p> : null}
          </>
        ) : null}
      </section>

      {spec.sslModes.length > 0 ? (
        <section aria-label="SSL" className="flex flex-col gap-md">
          <Select
            label="SSL mode"
            labelAdornment={agentMark(fill, "ssl_mode")}
            block
            alignItemWithTrigger={false}
            value={draft.sslMode}
            onValueChange={(next) => next && patch({ sslMode: next as DbSslModeVM })}
            options={spec.sslModes.map((m) => ({ value: m, label: SSL_MODE_LABEL[m] }))}
            helper={MODE_HELPER[draft.sslMode]}
            disabled={disabled}
          />
          {below ? (
            <p role="status" data-part="db-ssl-weak" className="m-0 text-small text-status-warning">
              The default for this server is {SSL_MODE_LABEL[modeDefault]}.{" "}
              {draft.sshConfigId !== "" ? "A tunnel does not make the database's own connection safe." : "The host is not on this machine."}
            </p>
          ) : null}
          {verifies ? (
            <FilePathField
              label="CA file"
              labelAdornment={agentMark(fill, "ca_path")}
              value={draft.caPath}
              onChange={(caPath) => patch({ caPath })}
              pick={pickFile}
              disabled={disabled}
              error={err("caPath")}
              placeholder="/path/to/ca.pem"
            />
          ) : null}
          {spec.sslClientCert && draft.sslMode !== "disable" ? (
            <>
              <FilePathField
                label="Client certificate file"
                labelAdornment={agentMark(fill, "cert_path")}
                value={draft.certPath}
                onChange={(certPath) => patch({ certPath })}
                pick={pickFile}
                disabled={disabled}
                error={err("certPath")}
                placeholder="/path/to/client-cert.pem"
              />
              <FilePathField
                label="Client key file"
                labelAdornment={agentMark(fill, "key_path")}
                value={draft.keyPath}
                onChange={(keyPath) => patch({ keyPath })}
                pick={pickFile}
                disabled={disabled}
                error={err("keyPath")}
                placeholder="/path/to/client-key.pem"
              />
              {draft.keyPath !== "" ? (
                <div className="flex flex-col gap-xs">
                  <TextField
                    label="Client key password"
                    variant="secret"
                    noReveal
                    value={draft.keyPassword}
                    onValueChange={(keyPassword) => patch({ keyPassword })}
                    placeholder={draft.hasKeyPassword && !draft.clearKeyPassword ? "Stored. Type to replace." : "Leave empty if none"}
                    helper="Write-only. Kept with the same save mode as the password."
                    disabled={disabled}
                  />
                  {draft.id !== "" && draft.hasKeyPassword ? (
                    <div>
                      <Button
                        size="xs"
                        variant="ghost"
                        aria-pressed={draft.clearKeyPassword}
                        disabled={disabled}
                        onClick={() => patch({ clearKeyPassword: !draft.clearKeyPassword, keyPassword: "" })}
                      >
                        {draft.clearKeyPassword ? "Keep the stored key password" : "Remove the stored key password"}
                      </Button>
                    </div>
                  ) : null}
                </div>
              ) : null}
            </>
          ) : null}
        </section>
      ) : null}
    </div>
  );
}
