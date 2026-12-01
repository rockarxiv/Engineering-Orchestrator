/**
 * The recorder's global setup (W7b; `setup.record.ts` records, this keeps).
 *
 * Before the run it makes the directory each test file writes its calls to;
 * after the run it gathers them, by test file name so the order does not
 * depend on which worker finished first, into one recording per family of
 * functions, Brotli-packed as every recording under `rust/` is, in
 * `rust/eo-engine/recordings/`. A file is rewritten only when what it holds
 * changed.
 */
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { brotliCompressSync, brotliDecompressSync, constants as zlib } from "node:zlib";
import type { Recording } from "./codec.record.js";

/** Which recording each function's calls are kept in. */
export const FAMILIES: Record<string, string> = {
  tick: "scheduler",
  dispatchBlocker: "scheduler",
  dispatchBlockers: "scheduler",
  hasDispatchableItem: "scheduler",
  touchesHold: "scheduler",
  touchesHolds: "scheduler",
  touchesHoldsOver: "scheduler",
  assembleContext: "context",
  assembleFollowUpContext: "context",
  assembleSeedContext: "context",
  validatePipeline: "pipeline",
  webhookReach: "pipeline",
  outsideReachByStep: "pipeline",
  entryRuleProblems: "pipeline",
  briefProblems: "pipeline",
};

export const RECORDINGS_DIR = join(dirname(fileURLToPath(import.meta.url)), "../../../../rust/eo-engine/recordings");

export default function setup(): () => void {
  const dir = mkdtempSync(join(tmpdir(), "eo-native-record-"));
  process.env.EO_NATIVE_RECORD_DIR = dir;
  return () => {
    const byFamily = new Map<string, string[]>();
    for (const file of readdirSync(dir).sort()) {
      for (const line of readFileSync(join(dir, file), "utf8").split("\n")) {
        if (line === "") continue;
        const recording = JSON.parse(line) as Recording;
        const family = FAMILIES[recording.fn];
        if (family === undefined) continue;
        const lines = byFamily.get(family) ?? [];
        lines.push(line);
        byFamily.set(family, lines);
      }
    }
    rmSync(dir, { recursive: true, force: true });
    mkdirSync(RECORDINGS_DIR, { recursive: true });
    for (const [family, lines] of byFamily) {
      const bytes = Buffer.from(lines.join("\n") + "\n");
      const packed = join(RECORDINGS_DIR, `${family}.jsonl.br`);
      if (existsSync(packed) && brotliDecompressSync(readFileSync(packed)).equals(bytes)) continue;
      const params = { [zlib.BROTLI_PARAM_QUALITY]: 11, [zlib.BROTLI_PARAM_LGWIN]: 24, [zlib.BROTLI_PARAM_SIZE_HINT]: bytes.length };
      writeFileSync(packed, brotliCompressSync(bytes, { params }));
      console.log(`${family}: ${lines.length} calls, ${bytes.length} bytes, ${readFileSync(packed).length} packed`);
    }
  };
}
