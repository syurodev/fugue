import { describe, expect, it } from "vitest";
import type { ApiCollectionVM, ApiRequestSummaryVM } from "../../../data";
import { buildRows, copyName, folderNameError, folderPaths, matchesQuery, methodChip, methodHue, parentFolder, slugOf, uniqueRequestPath } from "./tree";

const req = (path: string, name: string, method = "GET"): ApiRequestSummaryVM => ({ path, id: `id-${path}`, name, protocol: "http", method, version: "v1" });
const collection = (requests: ApiRequestSummaryVM[], folders: string[] = []): ApiCollectionVM => ({
  requests,
  folders: folders.map((f) => ({ path: `${f}/collection.yaml`, name: f.split("/").at(-1) ?? f, variables: [], auth: null, headers: [] })),
  brokenFiles: [],
  duplicateIds: [],
});

const sample = collection([
  req(".fugue/api/ping.request.yaml", "Ping"),
  req(".fugue/api/users/get-user.request.yaml", "Get user"),
  req(".fugue/api/users/create-user.request.yaml", "Create user", "POST"),
  req(".fugue/api/users/admin/delete-user.request.yaml", "Delete user", "DELETE"),
]);

const labels = (rows: ReturnType<typeof buildRows>) =>
  rows.map((r) => `${" ".repeat(r.depth)}${r.kind === "folder" ? `${r.expanded ? "v" : ">"} ` : ""}${r.name}`);

describe("buildRows", () => {
  it("lists folders before requests and hides what a closed folder holds", () => {
    const rows = buildRows({ collection: sample, expanded: new Set(), query: "", draftFolders: new Set() });
    expect(labels(rows)).toEqual(["> users", "Ping"]);
  });

  it("opens a folder when its path is in the open set, folders first inside it, each sorted by name", () => {
    const rows = buildRows({ collection: sample, expanded: new Set([".fugue/api/users"]), query: "", draftFolders: new Set() });
    expect(labels(rows)).toEqual(["v users", " > admin", " Create user", " Get user", "Ping"]);
  });

  it("shows a search's matches under their folders, all open, and hides folders with no match", () => {
    const rows = buildRows({ collection: sample, expanded: new Set(), query: "user", draftFolders: new Set() });
    expect(labels(rows)).toEqual(["v users", " v admin", "  Delete user", " Create user", " Get user"]);
  });

  it("matches on name, path and method, and ignores case", () => {
    const post = req(".fugue/api/x/create.request.yaml", "Make", "POST");
    expect(matchesQuery(post, "make")).toBe(true);
    expect(matchesQuery(post, "X/CREATE")).toBe(true);
    expect(matchesQuery(post, "post")).toBe(true);
    expect(matchesQuery(post, "patch")).toBe(false);
    expect(matchesQuery(post, "  ")).toBe(true);
  });

  it("matches the URL text read from the file, as written, and shows a request once its URL is known", () => {
    const get = req(".fugue/api/users/get-user.request.yaml", "Get user");
    expect(matchesQuery(get, "/v1/users/{{user_id}}")).toBe(false);
    expect(matchesQuery(get, "/v1/users/{{user_id}}", "{{base_url}}/v1/users/{{user_id}}")).toBe(true);
    expect(matchesQuery(get, "EXAMPLE.internal", "https://api.example.internal/v1")).toBe(true);
    const query = "api.example";
    const before = buildRows({ collection: sample, expanded: new Set(), query, draftFolders: new Set() });
    expect(labels(before)).toEqual([]);
    const urls = new Map([[".fugue/api/users/get-user.request.yaml", "https://api.example.internal/v1/users"]]);
    expect(labels(buildRows({ collection: sample, expanded: new Set(), query, draftFolders: new Set(), urls }))).toEqual(["v users", " Get user"]);
  });

  it("keeps a folder the user made and has not filled yet, except in a search", () => {
    const draft = new Set([".fugue/api/orders"]);
    expect(labels(buildRows({ collection: sample, expanded: new Set(), query: "", draftFolders: draft }))).toEqual(["> orders", "> users", "Ping"]);
    expect(labels(buildRows({ collection: sample, expanded: new Set(), query: "ping", draftFolders: draft }))).toEqual(["Ping"]);
  });

  it("never lists the environments folder as a collection folder", () => {
    const withEnv = collection([req(".fugue/api/ping.request.yaml", "Ping")], [".fugue/api/environments"]);
    expect(labels(buildRows({ collection: withEnv, expanded: new Set(), query: "", draftFolders: new Set() }))).toEqual(["Ping"]);
  });
});

describe("folderPaths", () => {
  it("adds every ancestor of a request and sorts", () => {
    expect(folderPaths(sample, new Set())).toEqual([".fugue/api/users", ".fugue/api/users/admin"]);
  });
});

describe("paths and names", () => {
  it("finds the parent folder, the root for a file at the top", () => {
    expect(parentFolder(".fugue/api/ping.request.yaml")).toBe(".fugue/api");
    expect(parentFolder(".fugue/api/users/get.request.yaml")).toBe(".fugue/api/users");
  });

  it("makes a slug from words, accents and Vietnamese đ, and never an empty one", () => {
    expect(slugOf("Lấy người dùng / v2!")).toBe("lay-nguoi-dung-v2");
    expect(slugOf("Đăng nhập")).toBe("dang-nhap");
    expect(slugOf("  ///  ")).toBe("request");
  });

  it("takes the first free path and lets a rename keep its own file", () => {
    const taken = new Set([".fugue/api/users/get-user.request.yaml", ".fugue/api/users/get-user-2.request.yaml"]);
    expect(uniqueRequestPath(".fugue/api/users", "Get user", taken)).toBe(".fugue/api/users/get-user-3.request.yaml");
    expect(uniqueRequestPath(".fugue/api/users", "Get user", taken, ".fugue/api/users/get-user.request.yaml")).toBe(".fugue/api/users/get-user.request.yaml");
  });

  it("names a copy, and a copy of a copy", () => {
    expect(copyName("Get user", new Set(["Get user"]))).toBe("Get user copy");
    expect(copyName("Get user copy", new Set(["Get user", "Get user copy"]))).toBe("Get user copy 2");
    expect(copyName("Get user", new Set(["Get user", "Get user copy", "Get user copy 2"]))).toBe("Get user copy 3");
  });

  it("refuses a folder name the file layer would not take", () => {
    const siblings = new Set(["users"]);
    expect(folderNameError("", siblings)).toBeDefined();
    expect(folderNameError("a/b", siblings)).toBeDefined();
    expect(folderNameError("..", siblings)).toBeDefined();
    expect(folderNameError(".hidden", siblings)).toBeDefined();
    expect(folderNameError("Environments", siblings)).toBeDefined();
    expect(folderNameError("Users", siblings)).toBeDefined();
    expect(folderNameError("orders", siblings)).toBeUndefined();
  });

  it("gives a chip per method and cuts the long ones", () => {
    expect(methodHue("GET")).toBe("green");
    expect(methodHue("DELETE")).toBe("red");
    expect(methodHue("TRACE")).toBe("teal");
    expect(methodChip("DELETE")).toBe("DEL");
    expect(methodChip("PATCH")).toBe("PTCH");
    expect(methodChip("")).toBe("—");
  });
});
