import { afterEach, describe, expect, it } from "vitest";
import { startFakeJira, type FakeJira } from "../testing/fakeJira.js";

/**
 * The scenario harness's fake Jira (testing/fakeJira.ts): what it answers, and what it records of
 * a request, since a recorded timeline holds both sides to exactly that.
 */
describe("the fake Jira", () => {
  let jira: FakeJira | null = null;
  afterEach(async () => {
    await jira?.close();
    jira = null;
  });

  it("answers from the first route with answers left, and a 404 in Jira's shape for anything else", async () => {
    jira = await startFakeJira([
      { method: "POST", path: "/rest/api/3/issue/KAN-1/comment", status: 201, json: { id: "1" }, times: 1 },
      { method: "POST", path: "/rest/api/3/issue/KAN-1/comment", status: 500, json: { errorMessages: ["down"] } },
      { method: "DELETE", path: "/rest/api/3/attachment/7", status: 204 },
      { method: "GET", path: "/x?y=1", text: "<html/>", contentType: "text/html" },
    ]);
    const send = (method: string, path: string): Promise<Response> => fetch(`${jira!.url}${path}`, { method });
    const first = await send("POST", "/rest/api/3/issue/KAN-1/comment");
    expect([first.status, await first.json()]).toEqual([201, { id: "1" }]);
    const second = await send("POST", "/rest/api/3/issue/KAN-1/comment");
    expect([second.status, await second.json()]).toEqual([500, { errorMessages: ["down"] }]);
    const deleted = await send("DELETE", "/rest/api/3/attachment/7");
    expect([deleted.status, await deleted.text()]).toEqual([204, ""]);
    const page = await send("GET", "/x?y=1");
    expect([page.status, page.headers.get("content-type"), await page.text()]).toEqual([200, "text/html", "<html/>"]);
    const missing = await send("GET", "/nowhere");
    expect([missing.status, await missing.json()]).toEqual([404, { errorMessages: ["The fake Jira has no route for GET /nowhere"] }]);
    expect(jira.busy).toBe(0);
    expect(jira.take().map((request) => `${request.method} ${request.path}`)).toEqual([
      "POST /rest/api/3/issue/KAN-1/comment",
      "POST /rest/api/3/issue/KAN-1/comment",
      "DELETE /rest/api/3/attachment/7",
      "GET /x?y=1",
      "GET /nowhere",
    ]);
    expect(jira.take()).toEqual([]);
  });

  it("records the headers either client is asked to send, and a form's boundary as <boundary>", async () => {
    jira = await startFakeJira([{ method: "POST", path: "/up", json: [{ id: "9" }] }]);
    const form = new FormData();
    form.append("file", new Blob([new Uint8Array([104, 105])], { type: "text/plain" }), "a.txt");
    await fetch(`${jira.url}/up`, { method: "POST", headers: { Authorization: "Bearer t", Accept: "application/json", "X-Atlassian-Token": "no-check" }, body: form });
    const [request] = jira.take();
    expect(request?.headers).toEqual({
      authorization: "Bearer t",
      accept: "application/json",
      "content-type": "multipart/form-data; boundary=<boundary>",
      "x-atlassian-token": "no-check",
      "accept-language": "*",
      "sec-fetch-mode": "cors",
      "user-agent": "node",
      "content-length": "169",
    });
    expect(request?.body).toBe('--<boundary>\r\nContent-Disposition: form-data; name="file"; filename="a.txt"\r\nContent-Type: text/plain\r\n\r\nhi\r\n--<boundary>--\r\n');
  });
});
