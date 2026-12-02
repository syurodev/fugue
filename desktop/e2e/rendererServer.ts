import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { CONTENT_SECURITY_POLICY, mimeOf } from "../src/main/appProtocol";

const DESKTOP_DIR = fs.existsSync(path.join(process.cwd(), "out", "renderer")) ? process.cwd() : path.resolve(process.cwd(), "desktop");
export const RENDERER_DIR = path.join(DESKTOP_DIR, "out", "renderer");
export const SHOTS_DIR = path.join(DESKTOP_DIR, "e2e", "shots");

/** Serves the built renderer with the same CSP the app protocol sends. */
export function startRendererServer(): Promise<{ url: string; close: () => Promise<void> }> {
  return new Promise((resolve, reject) => {
    const server = http.createServer((req, res) => {
      const reqUrl = new URL(req.url ?? "/", "http://127.0.0.1");
      const relPath = reqUrl.pathname === "/" ? "/index.html" : reqUrl.pathname;
      const target = path.resolve(RENDERER_DIR, `.${relPath}`);
      if (!target.startsWith(RENDERER_DIR + path.sep) || !fs.existsSync(target) || !fs.statSync(target).isFile()) {
        res.writeHead(404);
        res.end("Not found");
        return;
      }
      res.writeHead(200, { "Content-Type": mimeOf(target), "Content-Security-Policy": CONTENT_SECURITY_POLICY });
      fs.createReadStream(target).pipe(res);
    });
    server.on("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const addr = server.address();
      if (!addr || typeof addr === "string") {
        reject(new Error("failed to bind server address"));
        return;
      }
      resolve({ url: `http://127.0.0.1:${addr.port}`, close: () => new Promise<void>((done) => server.close(() => done())) });
    });
  });
}
