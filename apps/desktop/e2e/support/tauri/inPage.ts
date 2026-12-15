/**
 * What the Linux target runs inside the page to find what a spec's locator
 * names: Playwright's `getByRole`, `getByText`, `getByLabel` and CSS, chained
 * and filtered, with the element states its assertions read.
 *
 * Playwright resolves a locator with a script it injects into a page it
 * drives itself; it cannot drive WebKitGTK, so this is that script's part
 * the routed specs reach, written to the same rules (Playwright's
 * `roleSelectorEngine.ts`, `roleUtils.ts`, `selectorUtils.ts`): an ARIA
 * role from the `role` attribute or the element, the accessible name
 * worked out as accname 1.2 does, whitespace normalised, a string name or
 * text matched case-insensitively as a substring unless `exact`, a regular
 * expression tested as is; text matched on the smallest element holding
 * it; hidden elements left out of a role query. Where it is simpler than
 * Playwright's, it is simpler in what the specs do not reach.
 *
 * `engine` is sent as source (`Function.prototype.toString`) and must not
 * reach anything outside itself.
 */

export type TextMatch = { kind: "string"; value: string; exact: boolean } | { kind: "regex"; source: string; flags: string };

export type Step =
  | { kind: "css"; selector: string }
  | {
      kind: "role";
      role: string;
      name?: TextMatch;
      level?: number;
      includeHidden?: boolean;
      checked?: boolean;
      pressed?: boolean;
      expanded?: boolean;
      selected?: boolean;
      disabled?: boolean;
    }
  | { kind: "text"; text: TextMatch }
  | { kind: "label"; text: TextMatch }
  | { kind: "placeholder"; text: TextMatch }
  | { kind: "title"; text: TextMatch }
  | { kind: "testId"; id: string }
  | { kind: "nth"; index: number }
  | { kind: "filter"; hasText?: TextMatch; hasNotText?: TextMatch; has?: Step[]; hasNot?: Step[]; visible?: boolean };

/** One matched element's state, as the assertions read it. */
export interface Probe {
  visible: boolean;
  textContent: string;
  innerText: string;
  value: string | null;
  enabled: boolean;
  focused: boolean;
  editable: boolean;
  attributes: Record<string, string>;
  empty: boolean;
}

/** Where a click lands on the one match, or why it cannot yet. */
export type ClickAnswer = { ok: true; x: number; y: number; left: number; top: number } | { ok: false; reason: string; count: number };

export interface EngineApi {
  count(chain: Step[]): number;
  describe(chain: Step[]): string[];
  probe(chain: Step[]): { count: number; first: Probe | null };
  /**
   * Scrolls the one match into view and says where a click lands, or why it
   * cannot yet. With `guard`, the next pointer gesture is held to the match:
   * see `clickVerdict`.
   */
  clickPoint(chain: Step[], force: boolean, guard: boolean, done: (answer: ClickAnswer) => void): void;
  /**
   * Whether the gesture since `clickPoint` reached its match — `"ok"`, or
   * what it would have reached instead, in which case it was swallowed
   * whole — and stops holding gestures to it. `"ok"` too where no gesture
   * came, or the page was reloaded since. Not `"ok"` either where the press
   * reached the match but the `click` went elsewhere, the match still in the
   * page: the layout moved between press and release, so the browser handed
   * the click to an ancestor of both and the match never heard it.
   */
  clickVerdict(): string;
  focus(chain: Step[]): { ok: boolean; reason?: string; count: number };
  fill(chain: Step[], value: string): { ok: boolean; reason?: string; count: number };
  selectOption(chain: Step[], values: string[]): { ok: boolean; reason?: string; count: number; selected?: string[] };
  box(chain: Step[]): { count: number; box: { x: number; y: number; width: number; height: number } | null };
  one(chain: Step[]): { count: number; element: Element | null };
  all(chain: Step[]): Element[];
  inViewport(chain: Step[], done: (answer: { count: number; ratio: number }) => void): void;
}

export function engine(): EngineApi {
  type Text = { full: string; normalized: string };

  const normalize = (text: string): string => text.replace(/\u200b/g, "").trim().replace(/\s+/g, " ");

  const matcherOf = (match: TextMatch, against: "full" | "normalized" = "normalized"): ((text: Text) => boolean) => {
    if (match.kind === "regex") {
      const pattern = new RegExp(match.source, match.flags);
      return (text) => {
        pattern.lastIndex = 0;
        return pattern.test(against === "full" ? text.full : text.normalized);
      };
    }
    const wanted = normalize(match.value);
    if (match.exact) return (text) => text.normalized === wanted;
    const lower = wanted.toLowerCase();
    return (text) => text.normalized.toLowerCase().includes(lower);
  };

  const asText = (value: string): Text => ({ full: value, normalized: normalize(value) });

  // ─── Walking the tree, open shadow roots included ───

  // The shell draws the window controls into the page (`apps/shell/src/bridge.js`); Electron
  // draws them outside it, where no spec's locator reaches. Left out, so a locator finds what it
  // finds under Electron.
  const SHELL_CHROME = "data-eo-window-controls";

  const descendants = (root: Element | Document): Element[] => {
    const found: Element[] = [];
    const visit = (node: Element | Document | ShadowRoot): void => {
      for (let child = node.firstElementChild; child !== null; child = child.nextElementSibling) {
        if (child.hasAttribute(SHELL_CHROME)) continue;
        found.push(child);
        if (child.shadowRoot !== null) visit(child.shadowRoot);
        visit(child);
      }
    };
    if (root instanceof Element && root.shadowRoot !== null) visit(root.shadowRoot);
    visit(root);
    return found;
  };

  const parentOf = (element: Element): Element | null => {
    if (element.parentElement !== null) return element.parentElement;
    const root = element.parentNode;
    return root instanceof ShadowRoot ? root.host : null;
  };

  const style = (element: Element): CSSStyleDeclaration | null => {
    try {
      return getComputedStyle(element);
    } catch {
      return null;
    }
  };

  // ─── Hidden and visible ───

  const hiddenCache = new Map<Element, boolean>();
  const hiddenForAria = (element: Element): boolean => {
    const cached = hiddenCache.get(element);
    if (cached !== undefined) return cached;
    let hidden = false;
    if (["STYLE", "SCRIPT", "NOSCRIPT", "TEMPLATE"].includes(element.nodeName)) hidden = true;
    else if (element.getAttribute("aria-hidden") === "true") hidden = true;
    else {
      const computed = style(element);
      if (computed !== null && computed.display === "none") hidden = true;
      else {
        const parent = parentOf(element);
        if (parent !== null && hiddenForAria(parent)) hidden = true;
        else if (computed !== null && (computed.visibility === "hidden" || computed.visibility === "collapse")) hidden = true;
        else if (element.nodeName !== "SUMMARY" && parent !== null && parent.nodeName === "DETAILS" && !(parent as HTMLDetailsElement).open) hidden = true;
      }
    }
    hiddenCache.set(element, hidden);
    return hidden;
  };

  const visible = (element: Element): boolean => {
    const computed = style(element);
    if (computed === null) return true;
    if (computed.display === "contents") {
      for (let child = element.firstChild; child !== null; child = child.nextSibling) {
        if (child instanceof Element && visible(child)) return true;
        if (child.nodeType === Node.TEXT_NODE) {
          const range = document.createRange();
          range.selectNodeContents(child);
          const rects = range.getClientRects();
          for (const rect of Array.from(rects)) if (rect.width > 0 && rect.height > 0) return true;
        }
      }
      return false;
    }
    const checkable = element as Element & { checkVisibility?: () => boolean };
    if (typeof checkable.checkVisibility === "function" && !checkable.checkVisibility()) return false;
    if (computed.visibility !== "visible") return false;
    const rect = element.getBoundingClientRect();
    return rect.width > 0 && rect.height > 0;
  };

  // ─── Text, as Playwright's `elementText` ───

  const skipForText = (element: Element): boolean =>
    element.nodeName === "SCRIPT" || element.nodeName === "NOSCRIPT" || element.nodeName === "STYLE" || (document.head !== null && document.head.contains(element));

  const textCache = new Map<Element | ShadowRoot, Text>();
  const elementText = (root: Element | ShadowRoot): Text => {
    const cached = textCache.get(root);
    if (cached !== undefined) return cached;
    let full = "";
    if (!(root instanceof Element) || !skipForText(root)) {
      if (root instanceof HTMLInputElement && (root.type === "submit" || root.type === "button")) {
        full = root.value;
      } else {
        for (let child = root.firstChild; child !== null; child = child.nextSibling) {
          if (child.nodeType === Node.TEXT_NODE) full += child.nodeValue ?? "";
          else if (child instanceof Element) full += elementText(child).full;
        }
        if (root instanceof Element && root.shadowRoot !== null) full += elementText(root.shadowRoot).full;
      }
    }
    const text = asText(full);
    textCache.set(root, text);
    return text;
  };

  /** Matches on the smallest element holding the text, as `internal:text` does. */
  const textMatches = (element: Element, matcher: (text: Text) => boolean): boolean => {
    if (skipForText(element)) return false;
    if (!matcher(elementText(element))) return false;
    for (let child = element.firstChild; child !== null; child = child.nextSibling) {
      if (child instanceof Element && matcher(elementText(child))) return false;
    }
    if (element.shadowRoot !== null && matcher(elementText(element.shadowRoot))) return false;
    return true;
  };

  // ─── Roles ───

  const VALID_ROLES = new Set(
    (
      "alert alertdialog application article banner blockquote button caption cell checkbox code columnheader combobox complementary " +
      "contentinfo definition deletion dialog directory document emphasis feed figure form generic grid gridcell group heading img " +
      "insertion link list listbox listitem log main mark marquee math meter menu menubar menuitem menuitemcheckbox menuitemradio " +
      "navigation none note option paragraph presentation progressbar radio radiogroup region row rowgroup rowheader scrollbar search " +
      "searchbox separator slider spinbutton status strong subscript superscript switch tab table tablist tabpanel term textbox time " +
      "timer toolbar tooltip tree treegrid treeitem"
    ).split(" "),
  );

  const inSectioning = (element: Element): boolean => {
    for (let parent = parentOf(element); parent !== null; parent = parentOf(parent)) {
      if (["ARTICLE", "ASIDE", "MAIN", "NAV", "SECTION"].includes(parent.nodeName)) return true;
    }
    return false;
  };

  const hasExplicitName = (element: Element): boolean =>
    (element.getAttribute("aria-label") ?? "").trim() !== "" || (element.getAttribute("aria-labelledby") ?? "").trim() !== "";

  const implicitRole = (element: Element): string | null => {
    const tag = element.nodeName;
    switch (tag) {
      case "A":
      case "AREA":
        return element.hasAttribute("href") ? "link" : null;
      case "ARTICLE":
        return "article";
      case "ASIDE":
        return "complementary";
      case "BLOCKQUOTE":
        return "blockquote";
      case "BUTTON":
        return "button";
      case "CAPTION":
        return "caption";
      case "CODE":
        return "code";
      case "DATALIST":
        return "listbox";
      case "DD":
        return "definition";
      case "DEL":
        return "deletion";
      case "DETAILS":
        return "group";
      case "DFN":
      case "DT":
        return "term";
      case "DIALOG":
        return "dialog";
      case "EM":
        return "emphasis";
      case "FIELDSET":
      case "OPTGROUP":
        return "group";
      case "FIGURE":
        return "figure";
      case "FOOTER":
        return inSectioning(element) ? null : "contentinfo";
      case "FORM":
        return hasExplicitName(element) ? "form" : null;
      case "H1":
      case "H2":
      case "H3":
      case "H4":
      case "H5":
      case "H6":
        return "heading";
      case "HEADER":
        return inSectioning(element) ? null : "banner";
      case "HR":
        return "separator";
      case "HTML":
        return "document";
      case "IMG":
        return element.getAttribute("alt") === "" && !element.hasAttribute("title") ? "presentation" : "img";
      case "INPUT": {
        const input = element as HTMLInputElement;
        const type = input.type.toLowerCase();
        if (type === "hidden") return null;
        if (type === "button" || type === "submit" || type === "reset" || type === "image") return "button";
        if (type === "checkbox") return "checkbox";
        if (type === "radio") return "radio";
        if (type === "range") return "slider";
        if (type === "number") return "spinbutton";
        if (type === "search") return input.hasAttribute("list") ? "combobox" : "searchbox";
        if (["email", "tel", "text", "url", ""].includes(type)) return input.hasAttribute("list") ? "combobox" : "textbox";
        return "textbox";
      }
      case "INS":
        return "insertion";
      case "LI":
        return "listitem";
      case "MAIN":
        return "main";
      case "MARK":
        return "mark";
      case "MATH":
        return "math";
      case "MENU":
      case "OL":
      case "UL":
        return "list";
      case "METER":
        return "meter";
      case "NAV":
        return "navigation";
      case "OPTION":
        return "option";
      case "OUTPUT":
        return "status";
      case "P":
        return "paragraph";
      case "PROGRESS":
        return "progressbar";
      case "SEARCH":
        return "search";
      case "SECTION":
        return hasExplicitName(element) ? "region" : null;
      case "SELECT": {
        const select = element as HTMLSelectElement;
        return select.multiple || select.size > 1 ? "listbox" : "combobox";
      }
      case "STRONG":
        return "strong";
      case "SUB":
        return "subscript";
      case "SUP":
        return "superscript";
      case "svg":
      case "SVG":
        return "img";
      case "TABLE":
        return "table";
      case "TBODY":
      case "TFOOT":
      case "THEAD":
        return "rowgroup";
      case "TD":
        return "cell";
      case "TEXTAREA":
        return "textbox";
      case "TH":
        return "columnheader";
      case "TIME":
        return "time";
      case "TR":
        return "row";
      default:
        return null;
    }
  };

  const roleOf = (element: Element): string | null => {
    const explicit = (element.getAttribute("role") ?? "")
      .split(" ")
      .map((token) => token.trim())
      .find((token) => VALID_ROLES.has(token));
    if (explicit !== undefined) return explicit;
    return implicitRole(element);
  };

  // ─── Accessible names (accname 1.2, as Playwright's `getElementAccessibleName`) ───

  const FROM_CONTENT = new Set(
    "button cell checkbox columnheader gridcell heading link menuitem menuitemcheckbox menuitemradio option radio row rowheader switch tab tooltip treeitem".split(
      " ",
    ),
  );

  const pseudo = (element: Element, which: "::before" | "::after"): string => {
    try {
      const content = getComputedStyle(element, which).content;
      if (content === "none" || content === "normal" || content === "") return "";
      const quoted = /^"(.*)"$/.exec(content);
      return quoted !== null ? (quoted[1] ?? "") : "";
    } catch {
      return "";
    }
  };

  const labelsOf = (element: Element): Element[] => {
    const labelled = element as HTMLInputElement;
    return labelled.labels !== undefined && labelled.labels !== null ? Array.from(labelled.labels) : [];
  };

  type Options = { includeHidden: boolean; inLabelledBy: boolean; inContent: boolean; visited: Set<Element> };

  const childrenText = (element: Element, options: Options): string => {
    let text = pseudo(element, "::before");
    const nodes: Node[] = [];
    if (element.shadowRoot !== null) for (let child = element.shadowRoot.firstChild; child !== null; child = child.nextSibling) nodes.push(child);
    for (let child = element.firstChild; child !== null; child = child.nextSibling) nodes.push(child);
    for (const child of nodes) {
      if (child.nodeType === Node.TEXT_NODE) text += child.nodeValue ?? "";
      else if (child instanceof Element) {
        const token = alternative(child, { ...options, inContent: true });
        const display = style(child)?.display ?? "inline";
        text += display !== "inline" || child.nodeName === "BR" ? ` ${token} ` : token;
      }
    }
    return text + pseudo(element, "::after");
  };

  const alternative = (element: Element, options: Options): string => {
    if (options.visited.has(element)) return "";
    options.visited.add(element);
    if (!options.includeHidden && !options.inLabelledBy && hiddenForAria(element)) return "";

    const labelledBy = (element.getAttribute("aria-labelledby") ?? "").split(/\s+/).filter((id) => id !== "");
    if (!options.inLabelledBy && labelledBy.length > 0) {
      const root = element.getRootNode() as Document | ShadowRoot;
      const parts = labelledBy
        .map((id) => root.getElementById?.(id) ?? document.getElementById(id))
        .filter((target): target is HTMLElement => target !== null)
        .map((target) => alternative(target, { ...options, inLabelledBy: true, inContent: false, visited: new Set(options.visited) }));
      const joined = parts.join(" ");
      if (normalize(joined) !== "") return joined;
    }

    const role = roleOf(element);
    // A control inside the name being worked out gives its value (2C).
    if (options.inContent || options.inLabelledBy) {
      if (role === "textbox" || role === "searchbox") {
        if (element instanceof HTMLInputElement || element instanceof HTMLTextAreaElement) return element.value;
        return element.textContent ?? "";
      }
      if (role === "combobox" || role === "listbox") {
        if (element instanceof HTMLSelectElement) return Array.from(element.selectedOptions).map((option) => option.text).join(" ");
      }
    }

    const label = element.getAttribute("aria-label") ?? "";
    if (label.trim() !== "") return label;

    if (element instanceof HTMLInputElement && ["button", "submit", "reset"].includes(element.type)) {
      if (element.value !== "") return element.value;
      if (element.type === "submit") return "Submit";
      if (element.type === "reset") return "Reset";
    }
    if (element instanceof HTMLInputElement && element.type === "image") {
      const alt = element.getAttribute("alt") ?? "";
      if (alt !== "") return alt;
    }
    if (
      (element instanceof HTMLInputElement && element.type !== "hidden") ||
      element instanceof HTMLTextAreaElement ||
      element instanceof HTMLSelectElement ||
      element instanceof HTMLButtonElement ||
      element instanceof HTMLMeterElement ||
      element instanceof HTMLOutputElement ||
      element instanceof HTMLProgressElement
    ) {
      const labels = labelsOf(element).map((target) =>
        alternative(target, { ...options, inLabelledBy: false, inContent: true, visited: new Set([...options.visited]) }),
      );
      const joined = labels.join(" ");
      if (normalize(joined) !== "") return joined;
      if (!(element instanceof HTMLButtonElement)) {
        const title = element.getAttribute("title") ?? "";
        if (title.trim() !== "") return title;
        const placeholder = element.getAttribute("placeholder") ?? "";
        if (placeholder.trim() !== "") return placeholder;
        return "";
      }
    }
    if (element instanceof HTMLImageElement) {
      const alt = element.getAttribute("alt");
      if (alt !== null && alt.trim() !== "") return alt;
    }
    if (element instanceof HTMLFieldSetElement) {
      const legend = Array.from(element.children).find((child) => child.nodeName === "LEGEND");
      if (legend !== undefined) {
        const text = alternative(legend, { ...options, inContent: true });
        if (normalize(text) !== "") return text;
      }
    }
    if (element instanceof HTMLTableElement && element.caption !== null) {
      const text = alternative(element.caption, { ...options, inContent: true });
      if (normalize(text) !== "") return text;
    }
    if (element.nodeName === "FIGURE") {
      const caption = Array.from(element.children).find((child) => child.nodeName === "FIGCAPTION");
      if (caption !== undefined) {
        const text = alternative(caption, { ...options, inContent: true });
        if (normalize(text) !== "") return text;
      }
    }
    if (element instanceof SVGElement && element.nodeName.toLowerCase() === "svg") {
      const title = Array.from(element.children).find((child) => child.nodeName.toLowerCase() === "title");
      if (title !== undefined && normalize(title.textContent ?? "") !== "") return title.textContent ?? "";
    }

    // From content where the role allows it (2F), and always inside a name already being
    // worked out from content or a reference.
    if ((role !== null && FROM_CONTENT.has(role)) || options.inContent || options.inLabelledBy) {
      const text = childrenText(element, options);
      if (normalize(text) !== "") return text;
    }

    const title = element.getAttribute("title") ?? "";
    if (title.trim() !== "") return title;
    return "";
  };

  const nameCache = new Map<string, Map<Element, string>>();
  const accessibleName = (element: Element, includeHidden: boolean): string => {
    const key = includeHidden ? "hidden" : "shown";
    let cache = nameCache.get(key);
    if (cache === undefined) {
      cache = new Map();
      nameCache.set(key, cache);
    }
    const cached = cache.get(element);
    if (cached !== undefined) return cached;
    const name = normalize(alternative(element, { includeHidden, inLabelledBy: false, inContent: false, visited: new Set() }));
    cache.set(element, name);
    return name;
  };

  const ariaState = (element: Element, attribute: string): boolean | "mixed" | null => {
    const value = element.getAttribute(attribute);
    if (value === "true") return true;
    if (value === "false") return false;
    if (value === "mixed") return "mixed";
    return null;
  };

  const disabled = (element: Element): boolean => {
    const native = element as HTMLButtonElement;
    if (["BUTTON", "INPUT", "SELECT", "TEXTAREA", "OPTION", "OPTGROUP", "FIELDSET"].includes(element.nodeName) && native.disabled === true) return true;
    if (["BUTTON", "INPUT", "SELECT", "TEXTAREA"].includes(element.nodeName) && element.closest("fieldset:disabled") !== null) return true;
    for (let current: Element | null = element; current !== null; current = parentOf(current)) {
      if (current.getAttribute("aria-disabled") === "true") return true;
    }
    return false;
  };

  const matchesRole = (element: Element, step: Extract<Step, { kind: "role" }>): boolean => {
    if (roleOf(element) !== step.role) return false;
    if (step.includeHidden !== true && hiddenForAria(element)) return false;
    if (step.level !== undefined) {
      const explicit = Number(element.getAttribute("aria-level"));
      const level = Number.isInteger(explicit) && explicit > 0 ? explicit : /^H([1-6])$/.test(element.nodeName) ? Number(element.nodeName[1]) : null;
      if (level !== step.level) return false;
    }
    if (step.checked !== undefined) {
      const checked = element instanceof HTMLInputElement && (element.type === "checkbox" || element.type === "radio") ? element.checked : ariaState(element, "aria-checked") === true;
      if (checked !== step.checked) return false;
    }
    if (step.pressed !== undefined && (ariaState(element, "aria-pressed") === true) !== step.pressed) return false;
    if (step.expanded !== undefined && (ariaState(element, "aria-expanded") === true) !== step.expanded) return false;
    if (step.selected !== undefined) {
      const selected = element instanceof HTMLOptionElement ? element.selected : ariaState(element, "aria-selected") === true;
      if (selected !== step.selected) return false;
    }
    if (step.disabled !== undefined && disabled(element) !== step.disabled) return false;
    if (step.name !== undefined) {
      const name = accessibleName(element, step.includeHidden === true);
      if (!matcherOf(step.name)(asText(name))) return false;
    }
    return true;
  };

  const labelTexts = (element: Element): Text[] => {
    const ids = (element.getAttribute("aria-labelledby") ?? "").split(/\s+/).filter((id) => id !== "");
    if (ids.length > 0) {
      const root = element.getRootNode() as Document | ShadowRoot;
      const targets = ids.map((id) => root.getElementById?.(id) ?? document.getElementById(id)).filter((target): target is HTMLElement => target !== null);
      if (targets.length > 0) return targets.map((target) => elementText(target));
    }
    const label = element.getAttribute("aria-label");
    if (label !== null && label.trim() !== "") return [asText(label)];
    const input = element.nodeName === "INPUT" && (element as HTMLInputElement).type !== "hidden";
    if (input || ["BUTTON", "METER", "OUTPUT", "PROGRESS", "SELECT", "TEXTAREA"].includes(element.nodeName)) {
      return labelsOf(element).map((target) => elementText(target));
    }
    return [];
  };

  // ─── Resolving a chain ───

  const inOrder = (elements: Element[]): Element[] => {
    const unique = Array.from(new Set(elements));
    return unique.sort((a, b) => {
      if (a === b) return 0;
      const position = a.compareDocumentPosition(b);
      if (position & Node.DOCUMENT_POSITION_FOLLOWING || position & Node.DOCUMENT_POSITION_CONTAINED_BY) return -1;
      if (position & Node.DOCUMENT_POSITION_PRECEDING || position & Node.DOCUMENT_POSITION_CONTAINS) return 1;
      return 0;
    });
  };

  const within = (roots: (Element | Document)[], test: (element: Element) => boolean): Element[] =>
    inOrder(roots.flatMap((root) => descendants(root).filter(test)));

  const resolve = (chain: Step[], start: (Element | Document)[] = [document]): Element[] => {
    let current: (Element | Document)[] = start;
    for (const step of chain) {
      switch (step.kind) {
        case "css":
          if (step.selector.startsWith("xpath=") || step.selector.startsWith("/") || step.selector.startsWith("..")) {
            // Playwright's XPath engine: evaluated from each root, `..` its parent.
            const expression = step.selector.startsWith("xpath=") ? step.selector.slice("xpath=".length) : step.selector;
            current = inOrder(
              current.flatMap((root) => {
                const snapshot = document.evaluate(expression, root, null, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null);
                const found: Element[] = [];
                for (let index = 0; index < snapshot.snapshotLength; index += 1) {
                  const node = snapshot.snapshotItem(index);
                  if (node instanceof Element) found.push(node);
                }
                return found;
              }),
            );
            break;
          }
          current = inOrder(
            current.flatMap((root) => {
              const selector = step.selector.startsWith("css=") ? step.selector.slice("css=".length) : step.selector;
              const found = Array.from(root.querySelectorAll(selector));
              // Into open shadow roots, as Playwright's CSS engine pierces them.
              for (const host of descendants(root)) if (host.shadowRoot !== null) found.push(...Array.from(host.shadowRoot.querySelectorAll(selector)));
              return found;
            }),
          );
          break;
        case "role":
          current = within(current, (element) => matchesRole(element, step));
          break;
        case "text": {
          const matcher = matcherOf(step.text, "full");
          current = within(current, (element) => textMatches(element, matcher));
          break;
        }
        case "label": {
          const matcher = matcherOf(step.text, "full");
          current = within(current, (element) => labelTexts(element).some((text) => matcher(text)));
          break;
        }
        case "placeholder": {
          const matcher = matcherOf(step.text);
          current = within(current, (element) => element.hasAttribute("placeholder") && matcher(asText(element.getAttribute("placeholder") ?? "")));
          break;
        }
        case "title": {
          const matcher = matcherOf(step.text);
          current = within(current, (element) => element.hasAttribute("title") && matcher(asText(element.getAttribute("title") ?? "")));
          break;
        }
        case "testId":
          current = within(current, (element) => element.getAttribute("data-testid") === step.id);
          break;
        case "nth": {
          const elements = current.filter((node): node is Element => node instanceof Element);
          const picked = step.index < 0 ? elements[elements.length + step.index] : elements[step.index];
          current = picked === undefined ? [] : [picked];
          break;
        }
        case "filter": {
          const hasText = step.hasText === undefined ? undefined : matcherOf(step.hasText, "full");
          const hasNotText = step.hasNotText === undefined ? undefined : matcherOf(step.hasNotText, "full");
          current = current.filter((node) => {
            if (!(node instanceof Element)) return false;
            if (hasText !== undefined && !hasText(elementText(node))) return false;
            if (hasNotText !== undefined && hasNotText(elementText(node))) return false;
            if (step.has !== undefined && resolve(step.has, [node]).length === 0) return false;
            if (step.hasNot !== undefined && resolve(step.hasNot, [node]).length > 0) return false;
            if (step.visible !== undefined && visible(node) !== step.visible) return false;
            return true;
          });
          break;
        }
      }
    }
    return current.filter((node): node is Element => node instanceof Element);
  };

  /** A fresh resolve: the caches hold for one call, while the page stands still. */
  const fresh = <T>(work: () => T): T => {
    hiddenCache.clear();
    textCache.clear();
    nameCache.clear();
    return work();
  };

  const probeOf = (element: Element): Probe => {
    const attributes: Record<string, string> = {};
    for (const attribute of Array.from(element.attributes)) attributes[attribute.name] = attribute.value;
    const value =
      element instanceof HTMLInputElement || element instanceof HTMLTextAreaElement || element instanceof HTMLSelectElement ? element.value : null;
    const editable =
      !disabled(element) &&
      ((element instanceof HTMLInputElement && !element.readOnly) ||
        (element instanceof HTMLTextAreaElement && !element.readOnly) ||
        element instanceof HTMLSelectElement ||
        (element instanceof HTMLElement && element.isContentEditable));
    const empty =
      element instanceof HTMLInputElement || element instanceof HTMLTextAreaElement
        ? element.value === ""
        : normalize(element.textContent ?? "") === "" && element.children.length === 0;
    return {
      visible: visible(element),
      textContent: element.textContent ?? "",
      innerText: element instanceof HTMLElement ? element.innerText : (element.textContent ?? ""),
      value,
      enabled: !disabled(element),
      focused: (element.getRootNode() as Document | ShadowRoot).activeElement === element,
      editable,
      attributes,
      empty,
    };
  };

  const describeOne = (element: Element): string => {
    const html = element.outerHTML;
    return html.length > 200 ? `${html.slice(0, 200)}…` : html;
  };


  // The check Playwright makes as the pointer goes down, besides the one `clickPoint` makes
  // before it: a layout that moves between the two — a list that grows above the target, a
  // screen that re-renders — would otherwise hand the click to whatever is there now. The first
  // event of the gesture decides; a gesture aimed elsewhere is swallowed whole, so retrying it is
  // safe, and `clickVerdict` says so.
  const GESTURE = ["pointerdown", "mousedown", "pointerup", "mouseup", "click", "auxclick", "dblclick", "contextmenu"];
  //
  // A press that reached the match is not yet a click that did: if the layout moves between
  // press and release, the browser sends `click` to an ancestor of both, and a button's handler
  // never runs (a board's head that grew a line under the press, on Linux CI). So the guard
  // watches the `click` too, and a click that went elsewhere while the match is still there
  // counts as lost; one whose match went away was answered — a menu item closing its menu.
  let held: { verdict: string; element: Element; clicked: boolean; strayClick: string | null; release: () => void } | null = null;
  const disarm = () => {
    held?.release();
    held = null;
  };
  const arm = (element: Element) => {
    disarm();
    const state = { verdict: "waiting", element, clicked: false, strayClick: null as string | null, release: () => {} };
    const listener = (event: Event) => {
      const target = event.target;
      const reached = event.composedPath().includes(element);
      if (state.verdict === "waiting") {
        state.verdict = reached ? "ok" : `${target instanceof Element ? describeOne(target) : "something else"} received the click`;
      }
      if (event.type === "click") {
        if (reached) state.clicked = true;
        else state.strayClick ??= target instanceof Element ? describeOne(target) : "something else";
      }
      if (state.verdict === "ok") return;
      event.preventDefault();
      event.stopImmediatePropagation();
    };
    for (const type of GESTURE) window.addEventListener(type, listener, { capture: true });
    state.release = () => {
      for (const type of GESTURE) window.removeEventListener(type, listener, { capture: true });
    };
    held = state;
  };
  return {
    count: (chain) => fresh(() => resolve(chain).length),
    describe: (chain) => fresh(() => resolve(chain).slice(0, 5).map(describeOne)),
    probe: (chain) =>
      fresh(() => {
        const found = resolve(chain);
        const first = found[0];
        return { count: found.length, first: first === undefined ? null : probeOf(first) };
      }),
    clickPoint: (chain, force, guard, done) => {
      disarm();
      const found = fresh(() => resolve(chain));
      const element = found[0];
      if (found.length !== 1 || element === undefined) {
        done({ ok: false, reason: found.length === 0 ? "no element" : "strict", count: found.length });
        return;
      }
      if (!force) {
        if (!visible(element)) return done({ ok: false, reason: "not visible", count: 1 });
        if (disabled(element)) return done({ ok: false, reason: "disabled", count: 1 });
      }
      element.scrollIntoView({ block: "center", inline: "center", behavior: "instant" });
      const before = element.getBoundingClientRect();
      // Stable, as Playwright waits for: the same box across two frames, so a click does not
      // land where the element was before the layout moved it.
      const settled = () => {
        const rect = element.getBoundingClientRect();
        if (!element.isConnected || rect.x !== before.x || rect.y !== before.y || rect.width !== before.width || rect.height !== before.height) {
          done({ ok: false, reason: "not stable", count: 1 });
          return;
        }
        // WebDriver's pointer takes whole CSS pixels: the centre, rounded inside the element.
        const x = Math.min(Math.max(Math.round(rect.left + rect.width / 2), Math.ceil(rect.left)), Math.floor(rect.right - 1));
        const y = Math.min(Math.max(Math.round(rect.top + rect.height / 2), Math.ceil(rect.top)), Math.floor(rect.bottom - 1));
        if (!force) {
          const root = element.getRootNode() as Document | ShadowRoot;
          let hit: Element | null = root.elementFromPoint(x, y) ?? document.elementFromPoint(x, y);
          // Down through open shadow roots to what is really there.
          while (hit !== null && hit.shadowRoot !== null) {
            const inner = hit.shadowRoot.elementFromPoint(x, y);
            if (inner === null || inner === hit) break;
            hit = inner;
          }
          let reaches = false;
          for (let current: Element | null = hit; current !== null; current = parentOf(current)) {
            if (current === element) {
              reaches = true;
              break;
            }
          }
          if (!reaches) {
            done({ ok: false, reason: `${hit === null ? "nothing" : describeOne(hit)} would receive the click`, count: 1 });
            return;
          }
        }
        if (guard) arm(element);
        done({ ok: true, x, y, left: rect.left, top: rect.top });
      };
      // Two frames, or 100ms where frames are not coming (a window the compositor is not drawing).
      let fired = false;
      const once = () => {
        if (fired) return;
        fired = true;
        settled();
      };
      requestAnimationFrame(() => requestAnimationFrame(once));
      setTimeout(once, 100);
    },
    clickVerdict: () => {
      let verdict = held === null || held.verdict === "waiting" ? "ok" : held.verdict;
      if (held !== null && verdict === "ok" && !held.clicked && held.strayClick !== null && held.element.isConnected) {
        verdict = `the press reached it, but the layout moved before the release and ${held.strayClick} received the click`;
      }
      disarm();
      return verdict;
    },
    focus: (chain) =>
      fresh(() => {
        const found = resolve(chain);
        const element = found[0];
        if (found.length !== 1 || !(element instanceof HTMLElement || element instanceof SVGElement)) {
          return { ok: false, reason: found.length === 0 ? "no element" : found.length > 1 ? "strict" : "not focusable", count: found.length };
        }
        element.focus();
        return { ok: true, count: 1 };
      }),
    fill: (chain, value) =>
      fresh(() => {
        const found = resolve(chain);
        const element = found[0];
        if (found.length !== 1 || element === undefined) return { ok: false, reason: found.length === 0 ? "no element" : "strict", count: found.length };
        if (!visible(element)) return { ok: false, reason: "not visible", count: 1 };
        if (disabled(element)) return { ok: false, reason: "disabled", count: 1 };
        const field = element instanceof HTMLInputElement || element instanceof HTMLTextAreaElement ? element : null;
        if (field === null && !(element instanceof HTMLElement && element.isContentEditable)) {
          return { ok: false, reason: `not an <input>, <textarea> or contenteditable: ${describeOne(element)}`, count: 1 };
        }
        (element as HTMLElement).focus();
        if (field !== null) field.select();
        else {
          const range = document.createRange();
          range.selectNodeContents(element);
          const selection = window.getSelection();
          selection?.removeAllRanges();
          selection?.addRange(range);
        }
        // Typed, as Playwright's fill inserts text: the input events React listens for.
        if (value === "") document.execCommand("delete");
        else document.execCommand("insertText", false, value);
        const now = field !== null ? field.value : (element.textContent ?? "");
        if (now !== value && field !== null) {
          const prototype = field instanceof HTMLInputElement ? HTMLInputElement.prototype : HTMLTextAreaElement.prototype;
          Object.getOwnPropertyDescriptor(prototype, "value")?.set?.call(field, value);
          field.dispatchEvent(new Event("input", { bubbles: true }));
          field.dispatchEvent(new Event("change", { bubbles: true }));
        }
        return { ok: true, count: 1 };
      }),
    selectOption: (chain, values) =>
      fresh(() => {
        const found = resolve(chain);
        const element = found[0];
        if (found.length !== 1 || element === undefined) return { ok: false, reason: found.length === 0 ? "no element" : "strict", count: found.length };
        if (!(element instanceof HTMLSelectElement)) return { ok: false, reason: `not a <select>: ${describeOne(element)}`, count: 1 };
        if (disabled(element)) return { ok: false, reason: "disabled", count: 1 };
        const options = Array.from(element.options);
        const picked = values.map((wanted) => options.find((option) => option.value === wanted) ?? options.find((option) => option.label === wanted));
        if (picked.some((option) => option === undefined)) return { ok: false, reason: "no such option", count: 1 };
        for (const option of options) option.selected = picked.includes(option);
        const setter = Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "value")?.set;
        if (!element.multiple && picked[0] !== undefined) setter?.call(element, picked[0].value);
        element.dispatchEvent(new Event("input", { bubbles: true }));
        element.dispatchEvent(new Event("change", { bubbles: true }));
        return { ok: true, count: 1, selected: picked.map((option) => option?.value ?? "") };
      }),
    box: (chain) =>
      fresh(() => {
        const found = resolve(chain);
        const element = found[0];
        if (found.length !== 1 || element === undefined) return { count: found.length, box: null };
        if (!visible(element)) return { count: 1, box: null };
        const rect = element.getBoundingClientRect();
        return { count: 1, box: { x: rect.x, y: rect.y, width: rect.width, height: rect.height } };
      }),
    one: (chain) =>
      fresh(() => {
        const found = resolve(chain);
        return { count: found.length, element: found.length === 1 ? (found[0] ?? null) : null };
      }),
    all: (chain) => fresh(() => resolve(chain)),
    inViewport: (chain, done) => {
      const found = fresh(() => resolve(chain));
      const element = found[0];
      if (found.length !== 1 || element === undefined) {
        done({ count: found.length, ratio: 0 });
        return;
      }
      const observer = new IntersectionObserver((entries) => {
        observer.disconnect();
        done({ count: 1, ratio: entries[0]?.intersectionRatio ?? 0 });
      });
      observer.observe(element);
    },
  };
}

/**
 * A script body that makes sure the engine is in the page (a reload loses
 * it), then hands it to `body`, which reads it as `eo`.
 */
export function withEngine(body: string): string {
  return `if (!window.__eoE2E) Object.defineProperty(window, "__eoE2E", { value: (${engine.toString()})(), configurable: true });
const eo = window.__eoE2E;
${body}`;
}
