// The number tokens of the host's lexer (internal/database/classify/number.go), ported so the client ends a statement where the host
// does: a word glued to a number is part of it, so what follows is not read as a quote or a dollar quote.

import type { Scanner } from "./scanner";

export const isDigit = (c: number): boolean => c >= 0x30 && c <= 0x39;
const isBinDigit = (c: number): boolean => c === 0x30 || c === 0x31;
const isHexDigit = (c: number): boolean => isDigit(c) || ((c | 0x20) >= 0x61 && (c | 0x20) <= 0x66);
export const isWordStart = (c: number): boolean => c === 0x5f || c >= 0x80 || ((c | 0x20) >= 0x61 && (c | 0x20) <= 0x7a);
export const isWordChar = (c: number): boolean => isWordStart(c) || isDigit(c) || c === 0x24;

const DOT = 0x2e;
const PLUS = 0x2b;
const MINUS = 0x2d;
const LOWER_E = 0x65;

/** A digit, or a dot and a digit, starts a number. */
export const numberStart = (s: Scanner, c: number): boolean => isDigit(c) || (c === DOT && isDigit(s.peek(1)));

function isNumDigit(s: Scanner, c: number): boolean {
  return isDigit(c) || (s.dialect === "postgres" && c === 0x5f);
}

function skip(s: Scanner, ok: (c: number) => boolean): number {
  let n = 0;
  while (s.pos < s.src.length && ok(s.at(s.pos))) {
    s.pos++;
    n++;
  }
  return n;
}

function exponent(s: Scanner): void {
  const c = s.peek(0);
  if ((c | 0x20) !== LOWER_E) return;
  let i = 1;
  const sign = s.peek(1);
  if (sign === PLUS || sign === MINUS) i = 2;
  if (isDigit(s.peek(i))) {
    s.pos += i;
    skip(s, (d) => isNumDigit(s, d));
  }
}

function decimal(s: Scanner): void {
  skip(s, (d) => isNumDigit(s, d));
  if (s.peek(0) === DOT) {
    s.pos++;
    skip(s, (d) => isNumDigit(s, d));
  }
  exponent(s);
}

/** 0x, 0b (and, for PostgreSQL, 0o) numbers: the digits it had, or null when the text is no such number. */
function radix(s: Scanner): number | null {
  if (s.at(s.pos) !== 0x30) return null;
  let prefix = s.peek(1);
  // PostgreSQL takes 0X1F and 0B1; MySQL reads those as identifiers.
  if (s.dialect === "postgres") prefix |= 0x20;
  let isRadixDigit: (c: number) => boolean;
  if (prefix === 0x78) isRadixDigit = isHexDigit;
  else if (prefix === 0x62) isRadixDigit = isBinDigit;
  else if (prefix === 0x6f && s.dialect === "postgres") isRadixDigit = isDigit;
  else return null;
  s.pos += 2;
  return skip(s, (c) => isRadixDigit(c) || (s.dialect === "postgres" && c === 0x5f));
}

const isReal = (src: Uint8Array, from: number, to: number): boolean => {
  for (let i = from; i < to; i++) {
    const c = src[i] ?? 0;
    if (c === DOT || (c | 0x20) === LOWER_E) return true;
  }
  return false;
};

/** After a dot number an e that no exponent follows makes the server drop text, so the statement is not read (flagged). */
function mysqlDroppedText(s: Scanner, from: number): void {
  const c = s.peek(0);
  if ((c | 0x20) !== LOWER_E) return;
  let dotted = false;
  for (let i = from; i < s.pos; i++) dotted = dotted || s.at(i) === DOT;
  const sign = s.peek(1);
  if (dotted || sign === PLUS || sign === MINUS) s.markBad();
}

function mysqlNumber(s: Scanner): void {
  const start = s.pos;
  const digits = radix(s);
  if (digits !== null) {
    if (digits === 0 || isWordChar(s.peek(0))) {
      skip(s, isWordChar);
      s.addToken();
      return;
    }
    s.addToken();
    return;
  }
  decimal(s);
  mysqlDroppedText(s, start);
  // A plain integer with an identifier character after it is an identifier; a number with a dot or an exponent ends where it ends.
  if (isWordChar(s.peek(0)) && !isReal(s.src, start, s.pos)) {
    skip(s, isWordChar);
    s.addToken();
    return;
  }
  s.addToken();
}

function postgresNumber(s: Scanner): void {
  if (radix(s) === null) decimal(s);
  // Whatever word characters follow are junk to PostgreSQL 17 and a second token to 14: the statement is flagged.
  if (isWordChar(s.peek(0))) {
    s.markBad();
    skip(s, isWordChar);
  }
  s.addToken();
}

export function scanNumber(s: Scanner): void {
  if (s.dialect === "mysql") mysqlNumber(s);
  else postgresNumber(s);
}
