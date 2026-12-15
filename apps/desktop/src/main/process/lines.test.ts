import { PassThrough } from "node:stream";
import { describe, expect, it } from "vitest";
import { readLines } from "./lines.js";

function collect(write: (input: PassThrough) => void): Promise<{ lines: string[]; closed: boolean }> {
  const input = new PassThrough();
  const lines: string[] = [];
  return new Promise((resolve) => {
    readLines(input)
      .on("line", (line) => lines.push(line))
      .on("close", () => resolve({ lines, closed: true }));
    write(input);
  });
}

describe("readLines", () => {
  it("keeps a JSON line whole when a string in it holds U+2028 or U+2029", async () => {
    const message = { command: "gh pr", name: "a b" };
    const { lines } = await collect((input) => input.end(JSON.stringify(message) + "\n"));
    expect(lines).toHaveLength(1);
    expect(JSON.parse(lines[0]!)).toEqual(message);
  });

  it("ends a line at \\n, drops a \\r before it, and keeps what is left at the end", async () => {
    const { lines } = await collect((input) => input.end("one\r\ntwo\n\nthree"));
    expect(lines).toEqual(["one", "two", "", "three"]);
  });

  it("decodes UTF-8 split across chunks", async () => {
    const bytes = Buffer.from('{"a":"😀é"}\n', "utf8");
    const { lines } = await collect((input) => {
      for (let at = 0; at < bytes.length; at += 1) input.write(bytes.subarray(at, at + 1));
      input.end();
    });
    expect(lines).toEqual(['{"a":"😀é"}']);
  });

  it("closes once, when the stream ends or is destroyed", async () => {
    const input = new PassThrough();
    let closes = 0;
    const reader = readLines(input).on("close", () => (closes += 1));
    const lines: string[] = [];
    reader.on("line", (line) => lines.push(line));
    input.write("half");
    input.destroy();
    await new Promise((resolve) => setImmediate(resolve));
    expect(closes).toBe(1);
    expect(lines).toEqual(["half"]);
  });
});
