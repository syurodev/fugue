// A connect-es Transport over WorkerLink, so UI code uses the clients
// generated from the protos as usual: createClient(HostService, transport).
// Only unary and server-streaming calls exist in the Host API; client and bidi
// streaming fail as unimplemented. Request headers do not cross: the hostlink
// sets the only headers the host sees.
import {
  create,
  type DescMessage,
  type DescMethodStreaming,
  type DescMethodUnary,
  type MessageInitShape,
  type MessageShape,
  toBinary,
} from "@bufbuild/protobuf";
import { Code, ConnectError, type StreamResponse, type Transport, type UnaryResponse } from "@connectrpc/connect";
import { procedureOf } from "../../shared/allowlist";
import type { WorkerLink } from "./link";

function encode<I extends DescMessage>(schema: I, init: MessageInitShape<I>): Uint8Array {
  return toBinary(schema, create(schema, init));
}

/** Aborts the call after `timeoutMs` with deadline_exceeded, like connect-es does. */
function withDeadline(signal: AbortSignal | undefined, timeoutMs: number | undefined): { signal: AbortSignal | undefined; clear(): void } {
  if (timeoutMs === undefined) return { signal, clear: () => undefined };
  const ac = new AbortController();
  const timer = setTimeout(() => ac.abort(new ConnectError(`the call timed out after ${timeoutMs}ms`, Code.DeadlineExceeded)), timeoutMs);
  signal?.addEventListener("abort", () => ac.abort(signal.reason), { once: true });
  if (signal?.aborted) ac.abort(signal.reason);
  return { signal: ac.signal, clear: () => clearTimeout(timer) };
}

export function createWorkerTransport(link: WorkerLink): Transport {
  return {
    async unary<I extends DescMessage, O extends DescMessage>(
      method: DescMethodUnary<I, O>,
      signal: AbortSignal | undefined,
      timeoutMs: number | undefined,
      _header: HeadersInit | undefined,
      input: MessageInitShape<I>,
    ): Promise<UnaryResponse<I, O>> {
      const deadline = withDeadline(signal, timeoutMs);
      try {
        // The worker decoded the response with the method's output schema.
        const message = (await link.unary(procedureOf(method), encode(method.input, input), deadline.signal)) as MessageShape<O>;
        return { stream: false, service: method.parent, method, header: new Headers(), message, trailer: new Headers() };
      } finally {
        deadline.clear();
      }
    },

    async stream<I extends DescMessage, O extends DescMessage>(
      method: DescMethodStreaming<I, O>,
      signal: AbortSignal | undefined,
      timeoutMs: number | undefined,
      _header: HeadersInit | undefined,
      input: AsyncIterable<MessageInitShape<I>>,
    ): Promise<StreamResponse<I, O>> {
      if (method.methodKind !== "server_streaming") {
        throw new ConnectError(`${procedureOf(method)}: only unary and server-streaming calls are supported`, Code.Unimplemented);
      }
      let first: MessageInitShape<I> | undefined;
      for await (const item of input) {
        first = item;
        break;
      }
      if (first === undefined) throw new ConnectError("a server-streaming call needs one request message", Code.InvalidArgument);
      const deadline = withDeadline(signal, timeoutMs);
      const messages = link.stream(procedureOf(method), encode(method.input, first), deadline.signal) as AsyncIterable<MessageShape<O>>;
      const message: AsyncIterable<MessageShape<O>> = {
        [Symbol.asyncIterator]: () => {
          const it = messages[Symbol.asyncIterator]();
          return {
            next: () =>
              it.next().then(
                (r) => {
                  if (r.done) deadline.clear();
                  return r;
                },
                (e: unknown) => {
                  deadline.clear();
                  throw e;
                },
              ),
            return: (value) => {
              deadline.clear();
              return it.return?.(value) ?? Promise.resolve({ value: undefined, done: true });
            },
          };
        },
      };
      return { stream: true, service: method.parent, method, header: new Headers(), message, trailer: new Headers() };
    },
  };
}
