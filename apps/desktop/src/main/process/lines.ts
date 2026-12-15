import { EventEmitter } from "node:events";
import { StringDecoder } from "node:string_decoder";
import type { Readable } from "node:stream";

/**
 * The lines of a stream of JSON lines, one `line` event each, then `close` once the stream ends.
 *
 * `readline` was doing this job, and from Node 24 it ends a line at U+2028 and U+2029 as well as
 * at a line feed. `JSON.stringify` and serde_json both write those two unescaped inside a string,
 * since JSON allows it, so a message holding one arrived as two halves that are not JSON. The
 * message was dropped and its answer never came: a CLI tool saved with a line separator in its
 * command, for one, left the shell's write waiting forever. Every process EO reads JSON lines from
 * ends a line with `\n` (and perhaps `\r` before it), so that is the only place a line ends here.
 *
 * As `readline` does: text is UTF-8, decoded across chunk boundaries; a line's trailing `\r` is
 * not part of it; what is left after the last `\n` is a line of its own when the stream ends.
 */
export interface LineReader {
  on(event: "line", listener: (line: string) => void): this;
  on(event: "close", listener: () => void): this;
  once(event: "line", listener: (line: string) => void): this;
  once(event: "close", listener: () => void): this;
}

export function readLines(input: Readable): LineReader {
  const reader = new EventEmitter();
  const decoder = new StringDecoder("utf8");
  let pending = "";
  let closed = false;
  const emitLines = (text: string): void => {
    pending += text;
    let end = pending.indexOf("\n");
    while (end !== -1) {
      const line = pending.slice(0, end);
      pending = pending.slice(end + 1);
      reader.emit("line", line.endsWith("\r") ? line.slice(0, -1) : line);
      end = pending.indexOf("\n");
    }
  };
  const close = (): void => {
    if (closed) return;
    closed = true;
    emitLines(decoder.end());
    if (pending !== "") {
      const last = pending;
      pending = "";
      reader.emit("line", last.endsWith("\r") ? last.slice(0, -1) : last);
    }
    reader.emit("close");
  };
  input.on("data", (chunk: Buffer | string) => emitLines(typeof chunk === "string" ? chunk : decoder.write(chunk)));
  input.once("end", close);
  input.once("close", close);
  return reader as LineReader;
}
