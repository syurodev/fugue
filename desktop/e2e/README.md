# Desktop e2e

Playwright specs run against the built renderer (`out/renderer`) served by `rendererServer.ts` in headless
Chromium. No Electron window and no display server are needed.

```
bun run build && bunx playwright test      # or: bun run test:e2e
```

CI runs the same two commands in the `e2e` job of `.github/workflows/desktop.yml`.

## Golden PNGs

The PNGs in `e2e/shots` are evidence for reviewers (what the UI looked like when the spec ran). They are
never compared byte for byte: Chromium rewrites them with different bytes on every run (antialiasing,
font rasterisation, compression), so a byte comparison cannot tell a visual change from render noise.

- A spec asserts DOM state, text and computed styles, not the file.
- A spec that must compare two renders compares pixels (for example `Buffer.equals` on two screenshots
  taken in the same run with moving parts masked), never a committed file.
- Throwaway comparison images go to `testInfo.outputPath(...)`, not to `e2e/shots`.
- CI may rewrite `e2e/shots` in its ephemeral checkout; the job never commits them and never fails on a
  golden difference, only on an assertion.
- When a UI change is intended, regenerate the affected goldens, view them, and commit only those. Restore
  files that changed only in bytes with `git checkout -- <file>`.
