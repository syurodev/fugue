import { HostService } from "../gen/fugue/host/v1/host_pb";
import { VendorService } from "../gen/fugue/vendors/v1/vendors_pb";

export const ALLOWED_RULES: readonly Rule[] = [
  // HostStatusRequest has no fields.
  rule(HostService.method.hostStatus, "unary", 16),
  rule(HostService.method.subscribe, "stream", 1024),
  rule(VendorService.method.listSessions, "unary", VENDOR_REQUEST_MAX_BYTES),
];
