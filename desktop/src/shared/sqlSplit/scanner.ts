// The statement scanner of the host's classifier (internal/database/classify/lex.go), reduced to what the client needs: where each
// statement starts and ends. Same rules, same shared test table (internal/database/classify/testdata/split_cases.json). The host
// decides what runs and how it is classified; this only finds the statement at the cursor and draws its highlight.

import { isDigit, isWordChar, isWordStart, numberStart, scanNumber } from "./numbers";

export type SqlDialect = "postgres" | "mysql";

/** One statement as the scanner saw it. `start` and `end` are byte offsets; `exec` is a MySQL executable comment. */
export interface RawStatement {
  start: number;
  end: number;
  hasToken: boolean;
  exec: boolean;
  bad: boolean;
}

/** One reading of the lexically ambiguous parts: backslash escapes in every single-quoted string, double quotes as identifiers. */
interface Variant {
  readonly backslash: boolean;
  readonly dqIdent: boolean;
}

const variantsOf = (dialect: SqlDialect): readonly Variant[] =>
  dialect === "mysql"
    ? [
        { backslash: true, dqIdent: false },
        { backslash: false, dqIdent: false },
        { backslash: true, dqIdent: true },
        { backslash: false, dqIdent: true },
      ]
    : [
        { backslash: false, dqIdent: false },
        { backslash: true, dqIdent: false },
      ];

const SPACE = new Set([0x20, 0x09, 0x0a, 0x0d, 0x0c, 0x0b]);
const isSpace = (c: number): boolean => SPACE.has(c);
const code = (ch: string): number => ch.charCodeAt(0);
const QUOTE = code("'");
const DQUOTE = code('"');
const BACKTICK = code("`");
const BACKSLASH = code("\\");
const DASH = code("-");
const SLASH = code("/");
const STAR = code("*");
const HASH = code("#");
const SEMI = code(";");
const OPEN = code("(");
const CLOSE = code(")");
const DOLLAR = code("$");
const NEWLINE = 0x0a;
const CR = 0x0d;

export class Scanner {
  pos = 0;
  readonly out: RawStatement[] = [];
  private cur: RawStatement = { start: 0, end: 0, hasToken: false, exec: false, bad: false };

  constructor(
    readonly src: Uint8Array,
    readonly dialect: SqlDialect,
    private readonly variant: Variant,
  ) {}

  at(i: number): number {
    return this.src[i] ?? 0;
  }

  peek(n: number): number {
    return this.pos + n < this.src.length ? this.at(this.pos + n) : 0;
  }

  markBad(): void {
    this.cur.bad = true;
  }

  addToken(): void {
    this.cur.hasToken = true;
  }

  run(): RawStatement[] {
    while (this.pos < this.src.length) this.lex();
    this.finish(this.src.length);
    return this.out;
  }

  private finish(end: number): void {
    const stmt = this.cur;
    stmt.end = end;
    while (stmt.end > stmt.start && isSpace(this.at(stmt.end - 1))) stmt.end--;
    while (stmt.start < stmt.end && isSpace(this.at(stmt.start))) stmt.start++;
    this.out.push(stmt);
    this.cur = { start: end + 1, end: 0, hasToken: false, exec: false, bad: false };
  }

  private lex(): void {
    const c = this.at(this.pos);
    if (this.structural(c) || this.comment(c) || this.quote(c)) return;
    if (c === DOLLAR && this.dialect === "postgres" && this.dollar()) return;
    if (isWordStart(c)) {
      while (this.pos < this.src.length && isWordChar(this.at(this.pos))) this.pos++;
      this.addToken();
    } else if (numberStart(this, c)) {
      scanNumber(this);
    } else {
      // A NUL byte ends a MySQL comment early and the text, so the server may read something else than the scanner does.
      if (this.dialect === "mysql" && c === 0) this.markBad();
      this.addToken();
      this.pos++;
    }
  }

  private structural(c: number): boolean {
    if (isSpace(c)) this.pos++;
    else if (c === SEMI) {
      this.finish(this.pos);
      this.pos++;
    } else if (c === OPEN || c === CLOSE) {
      this.addToken();
      this.pos++;
    } else return false;
    return true;
  }

  private comment(c: number): boolean {
    if (this.lineComment()) return true;
    if (c === SLASH && this.peek(1) === STAR) {
      this.blockComment();
      return true;
    }
    return false;
  }

  private quote(c: number): boolean {
    if (c === QUOTE) this.quoted(QUOTE, this.backslashEscapes());
    else if (c === DQUOTE) this.quoted(DQUOTE, this.dialect === "mysql" && !this.variant.dqIdent ? this.variant.backslash : false);
    else if (c === BACKTICK && this.dialect === "mysql") this.quoted(BACKTICK, false);
    else return false;
    return true;
  }

  private endsLine(c: number): boolean {
    return c === NEWLINE || (this.dialect === "postgres" && c === CR);
  }

  /** PostgreSQL: -- always starts a comment. MySQL and MariaDB: # does, and -- only at the end of the text or before 0x01-0x20 and 0x7f. */
  private lineComment(): boolean {
    const c = this.at(this.pos);
    if (c === DASH && this.peek(1) === DASH) {
      if (this.dialect === "mysql" && !this.dashStartsComment()) return false;
    } else if (!(c === HASH && this.dialect === "mysql")) return false;
    while (this.pos < this.src.length && !this.endsLine(this.at(this.pos))) {
      if (this.dialect === "mysql" && this.at(this.pos) === 0) this.markBad();
      this.pos++;
    }
    return true;
  }

  private dashStartsComment(): boolean {
    if (this.pos + 2 >= this.src.length) return true;
    const c = this.at(this.pos + 2);
    if (c === 0) {
      this.markBad();
      return true;
    }
    if (c <= 0x20 || c === 0x7f) return true;
    // A byte of 0x80 or more is white space in some client character sets and not in others: the reading is unknown.
    if (c >= 0x80) this.markBad();
    return false;
  }

  private blockComment(): void {
    if (this.dialect === "mysql" && (this.peek(2) === code("!") || (this.peek(2) === code("M") && this.peek(3) === code("!")))) this.cur.exec = true;
    let depth = 1;
    this.pos += 2;
    while (this.pos < this.src.length) {
      const c = this.at(this.pos);
      if (this.dialect === "postgres" && c === SLASH && this.peek(1) === STAR) {
        depth++;
        this.pos += 2;
      } else if (c === STAR && this.peek(1) === SLASH) {
        depth--;
        this.pos += 2;
        if (depth === 0) return;
      } else {
        if (this.dialect === "mysql" && c === 0) this.markBad();
        this.pos++;
      }
    }
    this.markBad();
  }

  /** In an E'...' string a backslash always escapes; otherwise the variant says. */
  private backslashEscapes(): boolean {
    if (this.variant.backslash) return true;
    if (this.dialect === "mysql") return false;
    if (this.pos === 0 || (this.at(this.pos - 1) | 0x20) !== code("e")) return false;
    return this.pos === 1 || !isWordChar(this.at(this.pos - 2));
  }

  private quoted(q: number, backslash: boolean): void {
    this.addToken();
    this.pos++;
    while (this.pos < this.src.length) {
      const c = this.at(this.pos);
      if (backslash && c === BACKSLASH) this.pos += 2;
      else if (c === q && this.peek(1) === q) this.pos += 2;
      else if (c === q) {
        this.pos++;
        return;
      } else this.pos++;
    }
    this.pos = this.src.length;
    this.markBad();
  }

  /** A PostgreSQL dollar-quoted string; $1 is a parameter, and a $ inside an identifier is part of it. */
  private dollar(): boolean {
    if (this.pos > 0 && isWordChar(this.at(this.pos - 1))) return false;
    let end = this.pos + 1;
    while (end < this.src.length && isWordChar(this.at(end)) && this.at(end) !== DOLLAR) end++;
    if (end >= this.src.length || this.at(end) !== DOLLAR || (end > this.pos + 1 && isDigit(this.at(this.pos + 1)))) return false;
    const tag = this.src.subarray(this.pos, end + 1);
    this.addToken();
    for (let i = end + 1; i + tag.length <= this.src.length; i++) {
      if (matches(this.src, i, tag)) {
        this.pos = i + tag.length;
        return true;
      }
    }
    this.pos = this.src.length;
    this.markBad();
    return true;
  }
}

function matches(src: Uint8Array, at: number, tag: Uint8Array): boolean {
  for (let i = 0; i < tag.length; i++) if (src[at + i] !== tag[i]) return false;
  return true;
}

function sameScan(a: readonly RawStatement[], b: readonly RawStatement[]): boolean {
  return a.length === b.length && a.every((x, i) => x.end === b[i]?.end && x.exec === b[i]?.exec && x.bad === b[i]?.bad && x.start === b[i]?.start);
}

/**
 * Scans the text once for every way the server may read its quotes. When the readings disagree on where a statement ends, every
 * statement is flagged (the host then treats them as unknown); the statements are those of the dialect's default reading.
 */
export function scan(src: Uint8Array, dialect: SqlDialect): RawStatement[] {
  const [first, ...rest] = variantsOf(dialect);
  if (!first) return [];
  const base = new Scanner(src, dialect, first).run();
  for (const v of rest) {
    if (!sameScan(base, new Scanner(src, dialect, v).run())) {
      for (const s of base) s.bad = true;
      break;
    }
  }
  return base;
}
