// The patterns the boundary test uses to find code that talks to the network from the renderer or the kit (FUG-352): only the host sends
// to a user's URL. Kept apart so networkGuard.test.ts can pin what each pattern matches and what it leaves alone.

export const NETWORK_API =
  /(?<![\w$.])fetch\s*\(|\b(?:window|globalThis|self)\s*\.\s*fetch\b|\bXMLHttpRequest\b|\bWebSocket\b|\bEventSource\b|\bsendBeacon\b|from\s+["'](?:node:)?(?:https?|net|tls|dgram)["']|\b(?:import|require)\s*\(\s*["'](?:node:)?(?:https?|net|tls|dgram)["']\s*\)/;
