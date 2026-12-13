// The connection URL field (FUG-291, database.mdx §12). A URL can carry a password, so the field is an uncontrolled input: what
// the user types or pastes lives in the page's input and is never put in React state. A paste, or Enter, sends the text to
// the host once (ParseConnectionURL); the field then shows the URL without its password, and the host keeps the password until
// Save or Test takes it by handle.

import { useState } from "react";
import { Input } from "../../../kit";
import { classifyDbError, type DbParsedUrlVM, dbFailureText, useDbCall } from "../../data";
import { useEngines } from "./engines";
import { PENDING_DROPPED_TEXT } from "./model/databaseModel";

export interface UrlFieldProps {
  /** The URL without a password, as the draft holds it. */
  readonly shown: string;
  readonly disabled: boolean;
  readonly onParsed: (parsed: DbParsedUrlVM) => void;
  /** True while the host holds a password from an earlier paste. */
  readonly passwordHeld: boolean;
  /** True once an edit made the host refuse the held password: the field says to type it. */
  readonly passwordDropped: boolean;
  readonly placeholder: string;
}

export function UrlField({ shown, disabled, onParsed, passwordHeld, passwordDropped, placeholder }: UrlFieldProps) {
  // Only a text that starts like a URL of one of the engines is taken over; anything else pastes as plain text.
  const engines = useEngines();
  const schemes = engines.list.flatMap((e) => e.urlSchemes);
  const parse = useDbCall((actions, url: string) => actions.parseUrl(url));
  // Bumped after every parse: the input is remounted, which empties it of whatever was typed, password included.
  const [nonce, setNonce] = useState(0);
  const [error, setError] = useState<string | null>(null);

  const send = (text: string) => {
    if (text.trim() === "" || parse.isPending) return;
    setError(null);
    parse
      .run(text)
      .then(onParsed)
      .catch((e: unknown) => setError(dbFailureText(classifyDbError(e), schemes)))
      .finally(() => setNonce((n) => n + 1));
  };

  return (
    <div className="flex flex-col gap-xs" data-part="db-url-field">
      <label htmlFor="db-url" className="text-label text-fg select-none">
        Connection URL
      </label>
      <Input
        key={`${shown}:${nonce}`}
        id="db-url"
        type="text"
        defaultValue={shown}
        disabled={disabled}
        spellCheck={false}
        autoComplete="off"
        autoCorrect="off"
        autoCapitalize="off"
        placeholder={placeholder}
        aria-invalid={error ? true : undefined}
        onPaste={(event) => {
          const text = event.clipboardData.getData("text");
          if (!engines.isUrl(text)) return;
          event.preventDefault();
          send(text);
        }}
        onBlur={(event) => {
          // A URL typed by hand is read when the field is left, like a paste: the text is sent once and the input is emptied of it.
          const text = event.currentTarget.value;
          if (engines.isUrl(text) && text.trim() !== shown) send(text);
        }}
        onKeyDown={(event) => {
          if (event.key !== "Enter" || event.nativeEvent.isComposing) return;
          // Enter here reads the URL; it must not submit the whole form.
          event.preventDefault();
          send(event.currentTarget.value);
        }}
      />
      {error ? (
        <span role="alert" className="text-small text-status-danger">
          {error}
        </span>
      ) : passwordDropped ? (
        <span role="status" data-part="db-url-dropped" className="text-small text-status-warning">
          {PENDING_DROPPED_TEXT}
        </span>
      ) : (
        <span className="text-small text-fg-muted">
          {passwordHeld
            ? "The password from the URL is held by Fugue and was removed from this field. It is used when you save or test."
            : "Paste a URL to fill the fields. A password in it is taken out and kept by Fugue, not shown here."}
        </span>
      )}
    </div>
  );
}
