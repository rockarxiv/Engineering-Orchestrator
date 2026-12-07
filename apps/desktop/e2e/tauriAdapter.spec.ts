import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "@playwright/test";
import { closeApp, homeEnv, launchApp } from "./support/app.js";
import { expect } from "./support/expect.js";
import { target } from "./support/target.js";

/**
 * Linux's Tauri adapter fails where Playwright would (rust/W8.md E1): a
 * routed spec that passes proves something only if the adapter's
 * assertions can fail. Each of these must throw, and say why.
 */
test("the Tauri adapter's assertions and actions fail where Playwright's do", async () => {
  test.skip(target !== "tauri" || process.platform !== "linux", "Linux's Tauri adapter only");
  const home = mkdtempSync(path.join(tmpdir(), "eo e2e tauri adapter "));
  const { app, window } = await launchApp(homeEnv(home));
  try {
    const welcome = window.getByRole("heading", { name: "Welcome to EO" });
    await expect(welcome).toBeVisible();
    await expect(welcome).toHaveCount(1);
    await expect(welcome).toHaveText("Welcome to EO");
    await expect(window.getByRole("heading", { name: "welcome to", exact: true })).toHaveCount(0);

    await expect(expect(window.getByRole("heading", { name: "Nothing by this name" })).toBeVisible({ timeout: 500 })).rejects.toThrow(/toBeVisible\(\) failed after 500ms/);
    await expect(expect(welcome).not.toBeVisible({ timeout: 500 })).rejects.toThrow(/not\.toBeVisible/);
    await expect(expect(welcome).toHaveCount(2, { timeout: 500 })).rejects.toThrow(/toHaveCount\(2\)/);
    await expect(expect(welcome).toHaveText("Welcome", { timeout: 500 })).rejects.toThrow(/received: "Welcome to EO"/);
    // More than one match is a strict mode violation at once, not a wait.
    await expect(window.getByRole("button").click({ timeout: 500 })).rejects.toThrow(/strict mode violation/);
    // The shell's own window controls are not the page's, as under Electron.
    await expect(window.getByRole("button", { name: /close/i })).toHaveCount(0);

    // A click the layout moved away from as the pointer arrived is not handed to what moved
    // in: that gesture is swallowed, and the click is made again where its target now is.
    await window.evaluate(() => {
      const host = document.createElement("div");
      host.id = "eo-e2e-moving";
      host.style.cssText = "position: fixed; inset: 0 auto auto 0; width: 400px; height: 200px; z-index: 2147483646; background: white";
      const place = "position: absolute; left: 20px; top: 20px; width: 160px; height: 40px";
      const moving = document.createElement("button");
      moving.textContent = "Moving target";
      moving.style.cssText = place;
      const decoy = document.createElement("button");
      decoy.textContent = "Decoy";
      decoy.style.cssText = `${place}; display: none`;
      const count = (name: string) => () => {
        host.dataset[name] = String(Number(host.dataset[name] ?? "0") + 1);
      };
      moving.addEventListener("click", count("moving"));
      for (const type of ["pointerdown", "mousedown", "click"]) decoy.addEventListener(type, count("decoy"));
      let moved = false;
      document.addEventListener(
        "pointermove",
        () => {
          if (moved) return;
          moved = true;
          host.dataset["moved"] = "yes";
          moving.style.top = "120px";
          decoy.style.display = "block";
        },
        true,
      );
      host.append(moving, decoy);
      document.body.append(host);
    });
    await window.getByRole("button", { name: "Moving target" }).click();
    const counts = await window.evaluate(() => {
      const host = document.getElementById("eo-e2e-moving");
      return { moved: host?.dataset["moved"], moving: host?.dataset["moving"] ?? "0", decoy: host?.dataset["decoy"] ?? "0" };
    });
    // `moved`: the decoy really was under the pointer when it went down.
    expect(counts).toEqual({ moved: "yes", moving: "1", decoy: "0" });
  } finally {
    await closeApp(app);
    rmSync(home, { recursive: true, force: true });
  }
});
