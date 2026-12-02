import { create, toBinary } from "@bufbuild/protobuf";
import { base64Encode } from "@bufbuild/protobuf/wire";
import { Code, ConnectError } from "@connectrpc/connect";
import { describe, expect, it } from "vitest";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";
import { connectError, detailsFromJson, detailsOf, MAX_ERROR_DETAIL_BYTES, MAX_ERROR_DETAILS, publicCodeOf } from "./errorDetails";

const TYPE: string = ErrorDetailSchema.typeName;
const encoded = (code: string): Uint8Array => toBinary(ErrorDetailSchema, create(ErrorDetailSchema, { code }));
const json = (code: string, type = TYPE) => ({ type, value: base64Encode(encoded(code), "std_raw") });

describe("detailsFromJson", () => {
  it("keeps a valid ErrorDetail, with or without base64 padding", () => {
    const value = encoded("interaction.not_found");
    const padded = base64Encode(value, "std");
    expect(detailsFromJson([json("interaction.not_found"), { type: TYPE, value: padded }])).toHaveLength(2);
    expect(publicCodeOf(connectError("m", Code.NotFound, detailsFromJson([json("interaction.not_found")])))).toBe("interaction.not_found");
  });

  it.each([
    ["not an array", { type: TYPE }],
    ["null", null],
    ["a string", "details"],
    ["entries without a value", [{ type: TYPE }]],
    ["a non-string value", [{ type: TYPE, value: 5 }]],
    ["invalid base64", [{ type: TYPE, value: "!!!not base64!!!" }]],
    ["another type", [json("c", "other.Type")]],
    ["bytes that do not decode", [{ type: TYPE, value: base64Encode(new Uint8Array([0xff, 0xff]), "std_raw") }]],
    ["an empty message", [{ type: TYPE, value: "" }]],
    ["entries that are not objects", [1, null, "x"]],
  ])("drops %s", (_name, raw) => {
    expect(detailsFromJson(raw)).toEqual([]);
  });

  it("drops a detail above the size bound before decoding it", () => {
    expect(detailsFromJson([json("x".repeat(MAX_ERROR_DETAIL_BYTES))])).toEqual([]);
    expect(detailsFromJson([{ type: TYPE, value: "A".repeat(1_000_000) }])).toEqual([]);
  });

  it("keeps at most a few details", () => {
    const many = Array.from({ length: MAX_ERROR_DETAILS + 5 }, () => json("c"));
    expect(detailsFromJson(many)).toHaveLength(MAX_ERROR_DETAILS);
  });
});

describe("connectError and detailsOf", () => {
  it("revalidates details that cross the worker boundary", () => {
    const error = connectError("m", Code.Internal, [
      { type: TYPE, value: encoded("good") },
      { type: TYPE, value: new Uint8Array([0xff]) },
      { type: "other.Type", value: encoded("good") },
    ]);
    expect(error.details).toHaveLength(1);
    expect(detailsOf(error)).toEqual([{ type: TYPE, value: encoded("good") }]);
    expect(publicCodeOf(error)).toBe("good");
  });

  it("reads no code from an error without a detail, or from something that is not a ConnectError", () => {
    expect(publicCodeOf(new ConnectError("m", Code.NotFound))).toBeUndefined();
    expect(publicCodeOf(new Error("m"))).toBeUndefined();
    expect(publicCodeOf(undefined)).toBeUndefined();
  });
});
