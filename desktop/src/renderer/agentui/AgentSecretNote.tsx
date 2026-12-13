import { visibleText } from "../data";

/** Under a secret field of an agent-opened form: where the secret will go (agent-ui UIA-20). Follows the form's current host and port. */
export function AgentSecretNote({ secretName, host, port }: { readonly secretName: string; readonly host: string; readonly port: string }) {
  return (
    <p data-part="agent-secret-note" className="m-0 text-small text-fg-muted">
      The {secretName} is sent to{" "}
      <span className="font-mono text-code-small text-fg">
        {visibleText(host) || "(no host)"}:{visibleText(port)}
      </span>
      .
    </p>
  );
}
