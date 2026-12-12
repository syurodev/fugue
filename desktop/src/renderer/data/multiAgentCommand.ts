// The agy commands that start several model runs inside one session (FUG-185). Fugue has no live agy
// quota signal (vendor-runtime §5.3), so the desktop warns by command name alone. A swarm is parallelism
// inside one agy session, not a Fugue team, so no team wording is used.

/** The command names, without their slash. Compared exactly: `/swarmish` is another command. */
const MULTI_AGENT_COMMANDS: ReadonlySet<string> = new Set(["swarm", "teamwork", "run-workflow"]);

const VENDOR = "agy";

/**
 * The multi-agent command a prompt starts, or undefined. Only an `agy` session has these commands, and the
 * vendor reads a command only as the first word of the prompt, so the match is the first word after any
 * leading whitespace: `/` followed by exactly one of the names, ended by whitespace or the end of the text.
 * Arguments after the command are ignored; the same word later in the prompt is plain text.
 */
export function multiAgentCommand(vendor: string | undefined, text: string): string | undefined {
  if (vendor !== VENDOR) return undefined;
  const word = text.trimStart().split(/\s/u, 1)[0] ?? "";
  if (!word.startsWith("/")) return undefined;
  const name = word.slice(1);
  return MULTI_AGENT_COMMANDS.has(name) ? name : undefined;
}
