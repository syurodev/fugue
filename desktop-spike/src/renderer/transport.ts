// A connect-es Transport over an RpcLink, so UI code uses clients generated
// from the protos as usual (createClient(HostService, transport)).
import { create, toBinary, type DescMessage, type DescMethod, type Message } from "@bufbuild/protobuf";
import { Code, ConnectError, type StreamResponse, type Transport, type UnaryResponse } from "@connectrpc/connect";

export interface RpcLink {
  unary(path: string, body: Uint8Array, signal?: AbortSignal): Promise<Message>;
  stream(path: string, body: Uint8Array, signal?: AbortSignal): AsyncIterable<Message>;
}

export const procedure = (m: DescMethod) => `/${m.parent.typeName}/${m.name}`;
const encode = (schema: DescMessage, init: unknown) => toBinary(schema, create(schema, init as never));

export function createLinkTransport(link: RpcLink): Transport {
  return {
    async unary(method: any, signal: any, _timeout: any, _header: any, input: any): Promise<UnaryResponse<any, any>> {
      const message = await link.unary(procedure(method), encode(method.input, input), signal);
      return { stream: false, service: method.parent, method, header: new Headers(), message: message as never, trailer: new Headers() };
    },
    async stream(method: any, signal: any, _timeout: any, _header: any, input: AsyncIterable<any>): Promise<StreamResponse<any, any>> {
      if (method.methodKind !== "server_streaming") throw new ConnectError("only server streaming is supported", Code.Unimplemented);
      let first: unknown;
      for await (const i of input) {
        first = i;
        break;
      }
      const message = link.stream(procedure(method), encode(method.input, first), signal);
      return { stream: true, service: method.parent, method, header: new Headers(), message: message as never, trailer: new Headers() };
    },
  };
}
