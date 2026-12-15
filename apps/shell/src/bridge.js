// EO's preload, for the Tauri shell (apps/shell/LINK.md, "The renderer's side").
//
// Run by the webview before any page script, in every window. It gives the page what
// apps/desktop/src/preload puts there under Electron, `window.eo = { versions, ipc }`, so the
// renderer takes its desktop path (renderer/src/ipc/bridge.ts) unchanged:
//
// - `ipc.invoke(channel, payload)` resolves with the IpcResult. It goes to the shell's
//   `eo_invoke` command; `payload` travels with whether it was there at all, because the
//   contract tells `undefined` from `null` and JSON cannot.
// - `ipc.subscribe(channel, callback)` hears what is pushed on `push:<channel>` and returns the
//   way to stop. The shell delivers pushes by calling `__EO_SHELL_PUSH__`.
//
// For the main window it also stands in for what Electron draws natively (EO-668,
// platform/electron.ts `mainWindowChrome` on main): dragging by `.app-drag`, and on Windows and
// Linux the title bar overlay — the window controls at the title bar's ends (on Linux where the
// desktop's button layout puts them) and the `env(titlebar-area-*)` the renderer leaves room
// with. In every window, Electron's Toggle Developer Tools shortcut.
//
// The renderer's CSP (`script-src 'self'`) does not apply to this script or to what the shell
// evaluates, and Tauri's IPC falls back from its custom protocol, which `connect-src` refuses,
// to the webview's postMessage channel, which no CSP governs.
;(function () {
  'use strict'
  if (window.eo !== undefined) return

  const config = __EO_SHELL_CONFIG__

  // ─── window.eo ───

  /** Listeners by wire channel, the name the backend pushes on. */
  const listeners = new Map()

  function invoke(channel, payload) {
    const tauri = window.__TAURI_INTERNALS__
    if (tauri === undefined) {
      return Promise.resolve({ ok: false, error: { message: "EO's shell has not finished starting." } })
    }
    return tauri
      .invoke('eo_invoke', {
        channel,
        payload: payload === undefined ? null : payload,
        hasPayload: payload !== undefined
      })
      .catch((error) => ({ ok: false, error: { message: `EO's shell could not reach its backend: ${String(error)}` } }))
  }

  function subscribe(channel, callback) {
    const wire = `push:${channel}`
    let heard = listeners.get(wire)
    if (heard === undefined) {
      heard = new Set()
      listeners.set(wire, heard)
    }
    // Wrapped, so the same callback subscribed twice is two subscriptions, as with ipcRenderer.on.
    const listener = (payload) => callback(payload)
    heard.add(listener)
    return () => {
      heard.delete(listener)
    }
  }

  function deliver(message) {
    const heard = listeners.get(message.channel)
    if (heard === undefined) return
    const payload = Object.prototype.hasOwnProperty.call(message, 'payload') ? message.payload : undefined
    // A copy: a listener may unsubscribe itself while it is being called.
    for (const listener of [...heard]) {
      try {
        listener(payload)
      } catch (error) {
        console.error(`[eo] a listener for ${message.channel} threw`, error)
      }
    }
  }

  Object.defineProperty(window, '__EO_SHELL_PUSH__', { value: deliver })
  Object.defineProperty(window, 'eo', {
    // The shell's own versions (ui.rs `versions`), where Electron's preload hands over `process.versions`.
    value: Object.freeze({ versions: Object.freeze({ ...(config.versions || {}) }), ipc: Object.freeze({ invoke, subscribe }) }),
    enumerable: true
  })

  // Toggle Developer Tools, in every window, on the accelerator Electron's View menu gave it
  // (ui.rs `bridge_config`): Ctrl+Shift+I, or Alt+Cmd+I on macOS.
  const devtools = config.devtools
  if (devtools) {
    window.addEventListener(
      'keydown',
      (event) => {
        if (
          event.key.toLowerCase() !== devtools.key &&
          event.code !== `Key${devtools.key.toUpperCase()}`
        )
          return
        if (
          event.ctrlKey !== devtools.ctrl ||
          event.shiftKey !== devtools.shift ||
          event.altKey !== devtools.alt ||
          event.metaKey !== devtools.meta
        )
          return
        event.preventDefault()
        const tauri = window.__TAURI_INTERNALS__
        if (tauri !== undefined) tauri.invoke('eo_chrome', { action: 'toggleDevTools' }).catch(() => null)
      },
      true
    )
  }

  const chrome = config.chrome
  if (chrome === null) return

  // ─── The main window's chrome ───

  const state = { fullScreen: false, maximized: false, color: chrome.color, symbolColor: chrome.symbolColor }

  function window_(action) {
    const tauri = window.__TAURI_INTERNALS__
    if (tauri === undefined) return Promise.resolve(null)
    return tauri.invoke('eo_chrome', { action }).catch(() => null)
  }

  // Dragging. Electron moves the window from `-webkit-app-region: drag`; a webview that knows
  // the property (WebView2) is asked for it, and one that does not (WebKitGTK, WKWebView) reads
  // the rule packages/ui/src/styles.css writes, which is the only place EO says it.
  const appRegion =
    typeof CSS !== 'undefined' && (CSS.supports('app-region', 'drag') || CSS.supports('-webkit-app-region', 'drag'))
  const PRESSABLE =
    'a, button, input, select, textarea, summary, label, [role="button"], [role="tab"], [role="dialog"], [role="menu"], [contenteditable]'

  function dragRegion(target) {
    if (!(target instanceof Element)) return false
    if (appRegion) {
      for (let element = target; element !== null; element = element.parentElement) {
        const style = getComputedStyle(element)
        const region = style.getPropertyValue('app-region') || style.getPropertyValue('-webkit-app-region')
        if (region === 'drag') return true
        if (region === 'no-drag') return false
      }
      return false
    }
    const region = target.closest('.app-drag')
    if (region === null) return false
    const pressable = target.closest(PRESSABLE)
    if (pressable !== null && region.contains(pressable)) return false
    if (target.closest('.fixed') !== null) return false
    if (document.querySelector('.fixed.inset-0') !== null) return false
    return true
  }

  window.addEventListener(
    'mousedown',
    (event) => {
      if (event.button !== 0 || state.fullScreen || !dragRegion(event.target)) return
      event.preventDefault()
      void window_(event.detail === 2 ? 'toggleMaximize' : 'drag')
    },
    true
  )
  Object.defineProperty(window, '__EO_SHELL_DRAG_REGION__', { value: dragRegion })

  // What Electron's default menu answers on Windows and Linux, which EO never replaces: F11
  // toggles full screen, and Ctrl+Q quits, as a close would (Linux's "Quit" accelerator).
  // macOS has its own: the green traffic light, and the app menu Tauri gives it.
  if (chrome.shortcuts) {
    window.addEventListener(
      'keydown',
      (event) => {
        const plain = !event.altKey && !event.metaKey && !event.shiftKey
        if (event.key === 'F11' && plain && !event.ctrlKey) {
          event.preventDefault()
          void window_('toggleFullScreen')
        } else if (chrome.quitKey && plain && event.ctrlKey && (event.key === 'q' || event.key === 'Q')) {
          event.preventDefault()
          void window_('quit')
        }
      },
      true
    )
  }

  const controls = chrome.controls
  if (controls === null) {
    Object.defineProperty(window, '__EO_SHELL_CHROME__', {
      value: (update) => {
        Object.assign(state, update)
      }
    })
    return
  }

  // The title bar overlay: Electron's window controls, drawn over the title bar's ends. On Windows
  // all three are at the right; on Linux each end has what the desktop's button layout puts there
  // (ui.rs `button_layout`), as Electron's overlay follows GNOME's `button-layout`, and a change
  // to it is sent here as `leading` and `trailing`.
  const height = controls.height
  const layout = { leading: controls.leading || [], trailing: controls.trailing || ['minimize', 'maximize', 'close'] }
  const startWidth = () => layout.leading.length * controls.buttonWidth
  const endWidth = () => layout.trailing.length * controls.buttonWidth

  function area() {
    return state.fullScreen
      ? { x: '0px', y: '0px', width: '100vw', height: `${height}px` }
      : {
          x: `${startWidth()}px`,
          y: '0px',
          width: `calc(100vw - ${startWidth() + endWidth()}px)`,
          height: `${height}px`
        }
  }

  // `env(titlebar-area-*)` has no value outside an installed web app, so each inline style that
  // names one is rewritten with what the overlay would have answered. Only inline styles: that is
  // the only place the renderer uses them (renderer/src/chat/windowChrome.ts).
  const ENV = /env\(\s*titlebar-area-(x|y|width|height)\s*(?:,[^()]*(?:\([^()]*\)[^()]*)*)?\)/g
  const written = new WeakMap()
  const tracked = new Set()

  function rewrite(element) {
    const current = element.getAttribute('style')
    if (current === null) return
    let source
    if (current.includes('titlebar-area')) source = current
    else {
      const record = written.get(element)
      if (record === undefined || record.text !== current) return
      source = record.source
    }
    const values = area()
    const text = source.replace(ENV, (_, name) => values[name])
    written.set(element, { source, text })
    tracked.add(new WeakRef(element))
    if (text !== current) element.setAttribute('style', text)
  }

  function rewriteAll() {
    for (const reference of [...tracked]) {
      const element = reference.deref()
      if (element === undefined || !element.isConnected) tracked.delete(reference)
      else rewrite(element)
    }
  }

  new MutationObserver((mutations) => {
    for (const mutation of mutations) {
      if (mutation.type === 'attributes') rewrite(mutation.target)
      else
        for (const node of mutation.addedNodes) {
          if (!(node instanceof Element)) continue
          rewrite(node)
          for (const element of node.querySelectorAll('[style*="titlebar-area"]')) rewrite(element)
        }
    }
  }).observe(document, { subtree: true, childList: true, attributes: true, attributeFilter: ['style'] })

  // For what is placed by script rather than laid out (windowChrome.ts `windowControlsBox`).
  Object.defineProperty(navigator, 'windowControlsOverlay', {
    configurable: true,
    get: () => ({
      visible: !state.fullScreen,
      getTitlebarAreaRect: () =>
        new DOMRect(startWidth(), 0, Math.max(0, window.innerWidth - startWidth() - endWidth()), height),
      addEventListener() {},
      removeEventListener() {}
    })
  })

  const ICONS = {
    minimize: '<path d="M2 6h8" />',
    maximize: '<rect x="2.5" y="2.5" width="7" height="7" />',
    restore: '<rect x="2.5" y="4" width="5.5" height="5.5" /><path d="M4 2.5h5.5V8" />',
    close: '<path d="M2.5 2.5l7 7M9.5 2.5l-7 7" />'
  }
  const LABELS = { minimize: 'Minimise', maximize: 'Maximise', close: 'Close' }
  let host
  let root

  function paint() {
    if (host === undefined) return
    host.style.display = state.fullScreen ? 'none' : 'block'
    host.style.setProperty('--eo-controls-bg', state.color)
    host.style.setProperty('--eo-controls-ink', state.symbolColor)
    const toggle = root.querySelector('[data-action="maximize"] svg')
    if (toggle !== null) toggle.innerHTML = state.maximized ? ICONS.restore : ICONS.maximize
  }

  function button(action) {
    return `<button type="button" data-action="${action}" aria-label="${LABELS[action]}" title="${LABELS[action]}"><svg viewBox="0 0 12 12">${ICONS[action]}</svg></button>`
  }

  /** Each end's controls, in the layout's order; an end with none draws nothing. */
  function placeControls() {
    if (root === undefined) return
    for (const side of ['leading', 'trailing']) {
      const group = root.querySelector(`[data-side="${side}"]`)
      const actions = layout[side]
      group.style.display = actions.length === 0 ? 'none' : 'flex'
      group.style.width = `${actions.length * controls.buttonWidth}px`
      group.innerHTML = actions.map(button).join('')
    }
    paint()
  }

  function drawControls() {
    if (host !== undefined || document.body === null) return
    // One host for both ends, so `[data-eo-window-controls]` finds every control: it takes no
    // room itself, and each end is fixed to its corner of the window.
    host = document.createElement('div')
    host.setAttribute('data-eo-window-controls', '')
    host.style.cssText = 'position:fixed;top:0;left:0;width:0;height:0;z-index:2147483647;display:block;'
    root = host.attachShadow({ mode: 'open' })
    const close = controls.platform === 'windows' ? '#c42b1c' : 'color-mix(in srgb, var(--eo-controls-ink) 22%, transparent)'
    root.innerHTML =
      `<style>
        :host { all: initial; }
        .end { position: fixed; top: 0; height: ${height}px; display: flex; }
        .end[data-side="leading"] { left: 0; }
        .end[data-side="trailing"] { right: 0; }
        button { all: unset; box-sizing: border-box; width: ${controls.buttonWidth}px; height: 100%;
          display: flex; align-items: center; justify-content: center;
          background: var(--eo-controls-bg); color: var(--eo-controls-ink); cursor: default; }
        button:hover { background: color-mix(in srgb, var(--eo-controls-ink) 14%, var(--eo-controls-bg)); }
        button[data-action="close"]:hover { background: ${close}; color: ${controls.platform === 'windows' ? '#fff' : 'var(--eo-controls-ink)'}; }
        svg { width: 12px; height: 12px; fill: none; stroke: currentColor; stroke-width: 1; }
      </style>` + '<div class="end" data-side="leading"></div><div class="end" data-side="trailing"></div>'
    root.addEventListener('click', (event) => {
      const button = event.target instanceof Element ? event.target.closest('button') : null
      if (button === null) return
      const action = button.getAttribute('data-action')
      void window_(action === 'maximize' ? 'toggleMaximize' : action)
    })
    document.body.appendChild(host)
    placeControls()
  }

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', drawControls, { once: true })
  else drawControls()

  Object.defineProperty(window, '__EO_SHELL_CHROME__', {
    value: (update) => {
      const fullScreen = state.fullScreen
      const { leading, trailing, ...rest } = update
      Object.assign(state, rest)
      const moved = Array.isArray(leading) && Array.isArray(trailing)
      if (moved) {
        layout.leading = leading
        layout.trailing = trailing
        placeControls()
      } else paint()
      if (moved || fullScreen !== state.fullScreen) rewriteAll()
    }
  })
})()
