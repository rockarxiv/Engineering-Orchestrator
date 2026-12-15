import { createServer, type IncomingMessage, type Server, type ServerResponse } from "node:http";
import type { AddressInfo } from "node:net";
import type { JiraRequest, JiraRoute } from "./scenarios/format.js";

/**
 * The fake Jira the scenario harness serves (rust/CORE.md §3; W2's outbox and Jira).
 *
 * A real HTTP server on 127.0.0.1 and an ephemeral port, so the TypeScript's `fetch` and the
 * Rust core's client reach it the same way and neither side has a fake of its own: what EO sends
 * is recorded as it arrived, byte for byte, and answered from the scenario's routes. Nothing here
 * knows Jira beyond the shape of an answer; a scenario says what each request is answered with.
 *
 * - A request is answered by the first route whose method and path (with its query) match and
 *   which has answers left (`times`, unlimited when absent). Nothing matching is a 404 in
 *   Jira's own shape, so a request a scenario did not expect is recorded and fails loudly.
 * - What is recorded of a request: its method, its path, the headers either client is asked to
 *   send (names lower-cased, in a fixed order) and its body as text. A multipart boundary is
 *   undici's random `----formdata-undici-0` and eleven digits; it is recorded as
 *   `<boundary>`.
 * - `busy` counts requests received and not yet answered in full, for the harness's quiescence.
 * - `$FAKE_JIRA` in an answer is the server's own address, as a Jira's content URLs name it.
 */
export interface FakeJira {
  /** `http://127.0.0.1:<port>`. */
  readonly url: string;
  /** Requests not yet answered. */
  readonly busy: number;
  /** Every request so far, in the order they arrived; `take` empties it. */
  take(): JiraRequest[];
  close(): Promise<void>;
}

/** The headers recorded, in this order: what EO's request sets, and what Node's fetch adds of its own. */
const RECORDED_HEADERS = ["authorization", "accept", "content-type", "x-atlassian-token", "accept-language", "sec-fetch-mode", "user-agent", "content-length"];

const BOUNDARY = /----formdata-undici-0\d{11}/g;

export async function startFakeJira(routes: readonly JiraRoute[]): Promise<FakeJira> {
  const left = routes.map((route) => route.times ?? Number.POSITIVE_INFINITY);
  const requests: JiraRequest[] = [];
  let busy = 0;

  const answer = (request: IncomingMessage, response: ServerResponse, body: Buffer): void => {
    const method = request.method ?? "GET";
    const path = request.url ?? "/";
    const headers: Record<string, string> = {};
    for (const name of RECORDED_HEADERS) {
      const value = request.headers[name];
      if (value !== undefined) headers[name] = (Array.isArray(value) ? value.join(", ") : value).replace(BOUNDARY, "<boundary>");
    }
    requests.push({ method, path, headers, body: body.toString("utf8").replace(BOUNDARY, "<boundary>") });

    const index = routes.findIndex((route, at) => route.method === method && route.path === path && (left[at] ?? 0) > 0);
    const route = index === -1 ? undefined : routes[index];
    if (route === undefined) {
      response.writeHead(404, { "content-type": "application/json", connection: "close" });
      response.end(JSON.stringify({ errorMessages: [`The fake Jira has no route for ${method} ${path}`] }));
      return;
    }
    left[index] = (left[index] ?? 0) - 1;
    const status = route.status ?? 200;
    if (route.text !== undefined) {
      response.writeHead(status, { "content-type": route.contentType ?? "text/plain", connection: "close" });
      response.end(route.text.split("$FAKE_JIRA").join(url));
    } else if (route.json !== undefined) {
      response.writeHead(status, { "content-type": "application/json", connection: "close" });
      response.end(JSON.stringify(route.json).split("$FAKE_JIRA").join(url));
    } else {
      // Neither client keeps a connection open between requests, so nothing idles past a step.
      response.writeHead(status, { connection: "close" });
      response.end();
    }
  };

  let url = "";
  const server: Server = createServer((request, response) => {
    busy += 1;
    response.once("close", () => {
      busy -= 1;
    });
    const chunks: Buffer[] = [];
    request.on("data", (chunk: Buffer) => chunks.push(chunk));
    request.on("end", () => answer(request, response, Buffer.concat(chunks)));
  });
  await new Promise<void>((listening) => server.listen(0, "127.0.0.1", listening));
  const { port } = server.address() as AddressInfo;
  url = `http://127.0.0.1:${port}`;

  return {
    url,
    get busy() {
      return busy;
    },
    take: () => requests.splice(0),
    close: () =>
      new Promise<void>((closed) => {
        server.closeAllConnections();
        server.close(() => closed());
      }),
  };
}
