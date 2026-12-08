import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test, type Page } from "@playwright/test";
import { closeApp, homeEnv, launchApp, skipFirstRun } from "./support/app.js";
import { expect } from "./support/expect.js";

/**
 * Whether the shell moves the window from `element`: `bridge.js`' own
 * answer (`__EO_SHELL_DRAG_REGION__`), which reads `-webkit-app-region` where
 * the webview knows it (WebView2) and `.app-drag` where it does not
 * (WebKitGTK), with the same exceptions Chromium makes — a control in the
 * row, and anything under a backdrop.
 */
function regionOf(element: Element): "drag" | "no-drag" {
  const answer = (window as unknown as { __EO_SHELL_DRAG_REGION__?: (target: Element) => boolean }).__EO_SHELL_DRAG_REGION__;
  return answer?.(element) === true ? "drag" : "no-drag";
}

/** The window's viewport made `width` wide, or as near as the window's minimum lets it. */
async function widen(page: Page, width: number): Promise<number> {
  await page.setViewportSize({ width, height: 720 }).catch(() => {});
  return page.evaluate(() => window.innerWidth);
}

/**
 * The main window's top row is its title bar (EO-668).
 *
 * What jsdom cannot show: whether the shell takes the row as somewhere to
 * drag the window from and its controls as somewhere not to, and whether
 * the room the row leaves at its right end is the room the window controls
 * the shell draws (`apps/shell/src/bridge.js`) actually take. Asked of the
 * real window — the overlay on Windows and Linux; macOS draws its traffic
 * lights itself, and no driver reaches it.
 */
test("the top row drags the window and leaves room for the window controls", async () => {
  const scratch = mkdtempSync(path.join(tmpdir(), "eo e2e title bar "));
  const home = path.join(scratch, "home");
  mkdirSync(home, { recursive: true });

  const { app, window: page } = await launchApp(homeEnv(home));

  try {
    await skipFirstRun(page);
    const conversation = page.getByRole("region", { name: "Conversation" });
    const header = conversation.locator("header");
    await expect(header).toBeVisible({ timeout: 10_000 });

    const region = (locator: typeof header) => locator.evaluate(regionOf);
    expect(await region(header)).toBe("drag");
    expect(await region(header.getByRole("button", { name: "Hide the side panel" }))).toBe("no-drag");
    expect(await region(page.getByRole("button", { name: "Switch project" }))).toBe("no-drag");

    // A menu open in the rail puts its backdrop over the whole window. A drag
    // region would still move the window from under the backdrop: while one
    // is up, no part of the row is a handle.
    await page.getByRole("button", { name: "Switch project" }).click();
    await expect(page.getByRole("button", { name: "Switch project" })).toHaveAttribute("aria-expanded", "true");
    expect(await region(header)).toBe("no-drag");
    await page.keyboard.press("Escape");
    await expect(page.getByRole("button", { name: "Switch project" })).toHaveAttribute("aria-expanded", "false");
    expect(await region(header)).toBe("drag");

    const overlay = await page.evaluate(() => {
      const controls = (navigator as Navigator & { windowControlsOverlay?: { visible: boolean; getTitlebarAreaRect(): DOMRect } }).windowControlsOverlay;
      if (!controls?.visible) return null;
      const area = controls.getTitlebarAreaRect();
      return { height: area.height, controlsWidth: window.innerWidth - area.x - area.width };
    });

    if (process.platform === "darwin") {
      // The traffic lights are the system's, in the rail's top inset.
      expect(overlay).toBeNull();
      return;
    }

    // The overlay, as tall as the top row above its rule, at its right end.
    expect(overlay).not.toBeNull();
    expect(overlay!.height).toBe(51);
    expect(overlay!.controlsWidth).toBeGreaterThan(0);

    // The overview is at the window's right edge, with a strip of title
    // bar above it as tall as the controls drawn on it.
    const strip = page.getByRole("region", { name: "Overview" }).locator("xpath=preceding-sibling::div[1]");
    expect(await region(strip)).toBe("drag");
    expect((await strip.boundingBox())?.height).toBe(51);

    // Hidden, the conversation's header is at the edge, and ends short of the controls.
    await header.getByRole("button", { name: "Hide the side panel" }).click();
    await expect(page.getByRole("region", { name: "Overview" })).toHaveCount(0);
    const paddingEnd = await header.evaluate((element) => parseFloat(getComputedStyle(element).paddingRight));
    expect(paddingEnd).toBeCloseTo(20 + overlay!.controlsWidth, 0);
  } finally {
    await closeApp(app);
    rmSync(scratch, { recursive: true, force: true });
  }
});

/**
 * Nothing of EO's under the window controls at any width the window can
 * be (EO-668), in the layout that is widest at the top: the rail, the
 * conversation unfolded beside a board, and the canvas. The conversation
 * gives way before the canvas would be squeezed under the controls, and
 * the window goes no narrower than the three can share.
 *
 * Every control and every piece of text is measured where it is actually
 * visible — clipped by whatever scrolls it — against the rectangles the
 * overlay really occupies, at either end of the row.
 *
 * Twice on Linux: once as the machine has it, and once with the desktop's
 * button layout putting close and minimise at the left and maximise at the
 * right — GNOME's own setting, which the shell's overlay follows as
 * Electron's did (EO-670, `apps/shell/src/ui.rs` `watch_button_layout`),
 * handed to the launch through a GSettings keyfile in its home.
 */
for (const layout of [null, "close,minimize:maximize"]) {
  test(`nothing in the top row is under the window controls, however narrow the window${layout === null ? "" : ` (button layout ${layout})`}`, async () => {
    test.skip(process.platform === "darwin", "macOS draws its traffic lights in the rail's fixed inset; there is no overlay at the right edge");
    test.skip(layout !== null && process.platform !== "linux", "only a Linux desktop moves the overlay's controls");
    const scratch = mkdtempSync(path.join(tmpdir(), "eo e2e title bar widths "));
    const home = path.join(scratch, "home");
    mkdirSync(home, { recursive: true });
    if (layout !== null) {
      const settings = path.join(home, ".config", "glib-2.0", "settings");
      mkdirSync(settings, { recursive: true });
      writeFileSync(path.join(settings, "keyfile"), `[org/gnome/desktop/wm/preferences]\nbutton-layout='${layout}'\n`);
    }

    const { app, window: page } = await launchApp(homeEnv(home, layout === null ? {} : { GSETTINGS_BACKEND: "keyfile" }));

    try {
      await skipFirstRun(page);
      await page.getByRole("navigation", { name: "Main" }).getByRole("link").filter({ hasText: "Delivery" }).click();
      await expect(page.getByRole("region", { name: "Canvas" })).toBeVisible({ timeout: 10_000 });
      await expect(page.getByRole("region", { name: "Conversation" })).toBeVisible();

      // Never narrower than the rail, the conversation at 16rem and the canvas at its minimum can share.
      const minimum = await widen(page, 600);
      expect(minimum).toBe(760);

      type Overlay = { visible: boolean; getTitlebarAreaRect(): DOMRect };
      /** How wide the controls are by the overlay's own account: constant, so a resize has settled when it says so again. */
      const controlsWidth = () =>
        page.evaluate(() => {
          const area = (navigator as Navigator & { windowControlsOverlay?: Overlay }).windowControlsOverlay?.getTitlebarAreaRect();
          return area === undefined ? null : `${Math.round(area.x)}+${Math.round(window.innerWidth - area.x - area.width)}`;
        });
      const controls = await controlsWidth();
      expect(controls).not.toBeNull();
      const [start, end] = controls!.split("+").map(Number) as [number, number];
      expect(start + end).toBeGreaterThan(0);
      if (layout !== null) {
        // The layout's own: close and minimise at the left, maximise at the right, 32px each.
        expect([start, end]).toEqual([64, 32]);
        const drawn = await page.evaluate(() => {
          const root = document.querySelector("[data-eo-window-controls]")?.shadowRoot;
          const side = (name: string) => [...(root?.querySelectorAll(`[data-side="${name}"] button`) ?? [])].map((button) => button.getAttribute("data-action"));
          return { leading: side("leading"), trailing: side("trailing") };
        });
        expect(drawn).toEqual({ leading: ["close", "minimize"], trailing: ["maximize"] });
      }

      for (const width of [minimum, 800, 900, 1024, 1100]) {
        expect(await widen(page, width)).toBe(width);
        await expect.poll(controlsWidth).toBe(controls);

        const under = await page.evaluate(() => {
          const overlay = (navigator as Navigator & { windowControlsOverlay?: { visible: boolean; getTitlebarAreaRect(): DOMRect } }).windowControlsOverlay;
          if (!overlay?.visible) return ["no overlay"];
          const area = overlay.getTitlebarAreaRect();
          const start = area.x;
          const left = area.x + area.width;
          const bottom = area.height;
          const found: string[] = [];
          const interactive = "button, a, input, select, textarea, [role='tab'], [role='button']";
          for (const element of document.body.querySelectorAll("*")) {
            // The controls the shell draws are what is measured against, not something under them.
            if (element.closest("[data-eo-window-controls]") !== null) continue;
            const ownText = [...element.childNodes].some((node) => node.nodeType === Node.TEXT_NODE && node.textContent!.trim() !== "");
            if (!element.matches(interactive) && !ownText && element.tagName.toLowerCase() !== "svg") continue;
            // Where it is visible: its box, cut by every ancestor that clips.
            let box = element.getBoundingClientRect();
            let rect = { l: box.left, t: box.top, r: box.right, b: box.bottom };
            for (let parent = element.parentElement; parent; parent = parent.parentElement) {
              const style = getComputedStyle(parent);
              if (style.overflowX === "visible" && style.overflowY === "visible") continue;
              box = parent.getBoundingClientRect();
              rect = { l: Math.max(rect.l, box.left), t: Math.max(rect.t, box.top), r: Math.min(rect.r, box.right), b: Math.min(rect.b, box.bottom) };
            }
            if (rect.r - rect.l <= 0 || rect.b - rect.t <= 0) continue;
            if ((rect.r > left + 0.5 || rect.l < start - 0.5) && rect.t < bottom - 0.5) {
              found.push(`${element.tagName.toLowerCase()} "${(element.getAttribute("aria-label") ?? element.textContent ?? "").trim().slice(0, 40)}" ${Math.round(rect.l)}–${Math.round(rect.r)}`);
            }
          }
          return found;
        });
        expect(under, `at ${width}px wide`).toEqual([]);
      }
    } finally {
      await closeApp(app);
      rmSync(scratch, { recursive: true, force: true });
    }
  });
}

/**
 * The first-board tour's callout (EO-667) is placed by script, not laid
 * out, so `env()` cannot keep it clear of the window controls: it asks the
 * overlay where they are. Walked through every stop on the real window, at
 * the narrowest the window goes and at the width it opens at — where, before
 * it asked, the assistant's callout was drawn under them.
 */
test("no stop of the tour puts its callout under the window controls", async () => {
  test.skip(process.platform === "darwin", "macOS draws its traffic lights in the rail's fixed inset; there is no overlay at the right edge");
  test.setTimeout(120_000);
  const scratch = mkdtempSync(path.join(tmpdir(), "eo e2e title bar tour "));
  const home = path.join(scratch, "home");
  mkdirSync(home, { recursive: true });

  const { app, window: page } = await launchApp(homeEnv(home));

  try {
    await skipFirstRun(page);
    await expect(page.getByRole("region", { name: "Conversation" })).toBeVisible({ timeout: 10_000 });

    for (const width of [760, 1100]) {
      expect(await widen(page, width)).toBe(width);
      await page.evaluate(() => {
        window.location.hash = "#/settings?section=general";
      });
      await page.getByRole("button", { name: "Show the tour" }).click();
      const tour = page.getByRole("dialog", { name: "Tour" });

      for (let stop = 1; ; stop += 1) {
        await expect(tour).toContainText(`${stop} of `, { timeout: 15_000 });
        // Settled where it is going: the same box twice running.
        let last = "";
        await expect
          .poll(async () => {
            const now = JSON.stringify(await tour.boundingBox());
            const settled = now === last;
            last = now;
            return settled;
          })
          .toBe(true);
        const under = await page.evaluate(() => {
          const overlay = (navigator as Navigator & { windowControlsOverlay?: { visible: boolean; getTitlebarAreaRect(): DOMRect } }).windowControlsOverlay;
          if (!overlay?.visible) return "no overlay";
          const area = overlay.getTitlebarAreaRect();
          const callout = document.querySelector('[role="dialog"][aria-label="Tour"]')!.getBoundingClientRect();
          const title = document.querySelector('[role="dialog"][aria-label="Tour"] h2')?.textContent ?? "";
          return callout.right > area.x + area.width && callout.top < area.height ? `${title}: ${Math.round(callout.left)}–${Math.round(callout.right)} × ${Math.round(callout.top)}` : null;
        });
        expect(under, `at ${width}px wide, stop ${stop}`).toBeNull();
        const done = tour.getByRole("button", { name: "Done" });
        if ((await done.count()) > 0) {
          await done.click();
          break;
        }
        await tour.getByRole("button", { name: "Next" }).click();
      }
      await expect(tour).toHaveCount(0);
    }
  } finally {
    await closeApp(app);
    rmSync(scratch, { recursive: true, force: true });
  }
});
