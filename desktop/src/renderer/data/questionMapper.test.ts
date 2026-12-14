import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { PendingRequestSchema } from "../../gen/fugue/interaction/v1/interaction_pb";
import { pendingFromJson, pendingFromProto } from "./mappers";

describe("question header mapping (FUG-321)", () => {
  it("carries the vendor's question header from the JSON topic and the proto list", () => {
    expect(pendingFromJson({ request_id: "r", questions: [{ question_id: "q1", header: "Format", prompt: "p" }] }).questions[0]?.header).toBe("Format");
    expect(pendingFromJson({ request_id: "r", questions: [{ question_id: "q1", prompt: "p" }] }).questions[0]?.header).toBe("");
    const proto = pendingFromProto(create(PendingRequestSchema, { requestId: "r", questions: [{ questionId: "q1", header: "Sections", prompt: "p" }] }));
    expect(proto.questions[0]?.header).toBe("Sections");
  });
});
