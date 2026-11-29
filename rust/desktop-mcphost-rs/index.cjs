// Loads the wasm-bindgen (nodejs target) output built by `rust-anything build`.
const native = require('./pkg/desktop_mcphost_rs.js')

// Structured values cross as JSON text. JSON has no `undefined`, NaN, -0, bigint, Date, Map, Set
// or bytes, and Rust strings no lone surrogates: those travel as one-key marker objects
// (`{"$undefined": true}`, `{"$num": "NaN"}`, `{"$map": [[k, v]]}`, `{"$bytes": [...]}`, ...),
// the same markers recordings use.
const replacer = function (k, v) {
  const raw = this[k]
  if (raw instanceof Date) return { $date: Number.isNaN(raw.getTime()) ? 'Invalid' : raw.toISOString() }
  if (typeof Buffer !== 'undefined' && Buffer.isBuffer(raw)) return { $buffer: Array.from(raw) }
  if (raw instanceof Uint8Array) return { $bytes: Array.from(raw) }
  if (raw instanceof Map) return { $map: [...raw] }
  if (raw instanceof Set) return { $set: [...raw] }
  return v === undefined ? { $undefined: true }
    : typeof v === 'bigint' ? { $bigint: String(v) }
    : typeof v === 'number' ? (Number.isFinite(v) && !Object.is(v, -0) ? v : { $num: Object.is(v, -0) ? '-0' : String(v) })
    : typeof v === 'string' && !v.isWellFormed() ? { $utf16: Array.from({ length: v.length }, (_, i) => v.charCodeAt(i)) }
    : v
}
const encode = v => JSON.stringify(v, replacer)
const single = (v, key) => Object.keys(v).length === 1 && key in v
const revive = v => Array.isArray(v) ? v.map(revive)
  : v !== null && typeof v === 'object'
    ? (single(v, '$undefined') ? undefined
      : single(v, '$utf16') ? fromUnits(v.$utf16)
      : single(v, '$num') ? Number(v.$num)
      : single(v, '$bigint') ? BigInt(v.$bigint)
      : single(v, '$date') ? new Date(v.$date)
      : single(v, '$bytes') ? Uint8Array.from(v.$bytes)
      : single(v, '$buffer') ? Buffer.from(v.$buffer)
      : single(v, '$map') ? new Map(v.$map.map(([k, x]) => [revive(k), revive(x)]))
      : single(v, '$set') ? new Set(v.$set.map(revive))
      : Object.fromEntries(Object.entries(v).map(([k, x]) => [k, revive(x)])))
    : v
// Most results carry no marker: skip the walk unless the text has one.
const decode = text => {
  const value = JSON.parse(text)
  return text.includes('"$') ? revive(value) : value
}
const fromUnits = (units) => {
  let out = ''
  for (let i = 0; i < units.length; i += 8192)
    out += String.fromCharCode.apply(null, Array.prototype.slice.call(units, i, i + 8192))
  return out
}

module.exports = { ...native }
const specs = {
  describeAgentRemoval: [[1], 'raw', false],
  guideNamed: [[0], 'json', false],
  itemIdArgumentsOf: [[1], 'raw', false],
  withKeyAcceptingProperties: [[1, 0], 'json', false],
  boundaryArguments: [[1, 0], 'json', false],
  toLegacyShape: [[1], 'json', false],
  narrowingKeysFor: [[0], 'json', false],
  withNarrowingProperties: [[1, 0], 'json', false],
  splitArguments: [[1, 1], 'json', false],
  matches: [[1, 1], 'raw', false],
  narrowAnswer: [[1, 0, 1], 'json', false],
  answerSize: [[0, 1], 'raw', false],
  withinBudget: [[0, 1, 0, 0], 'json', false],
  renderProjects: [[1], 'raw', false],
  renderRepositories: [[1], 'raw', false],
  renderCurrentView: [[1], 'raw', false],
  renderItems: [[1], 'raw', false],
  renderItem: [[1, 1], 'raw', false],
  renderInbox: [[1], 'raw', false],
  renderMessageHandled: [[1], 'raw', false],
  renderRunEvents: [[1], 'raw', false],
  renderRuns: [[1], 'raw', false],
  renderRunSummary: [[1], 'raw', false],
  renderMemorySearch: [[1], 'raw', false],
  renderMemoryEntry: [[1], 'raw', false],
  renderMemoryConsolidations: [[1], 'raw', false],
  renderMemoryConsolidateNow: [[1], 'raw', false],
  renderMemoryConsolidationRestored: [[1], 'raw', false],
  renderEngineStatus: [[1], 'raw', false],
  renderAgents: [[1], 'raw', false],
  renderItemTypes: [[1], 'raw', false],
  renderRegistry: [[1], 'raw', false],
  renderPipelines: [[1], 'raw', false],
  renderPipeline: [[1], 'raw', false],
  renderModules: [[1], 'raw', false],
  renderMachineSpecific: [[1, 0], 'raw', false],
  renderModuleTests: [[1], 'raw', false],
  renderModuleVersions: [[1], 'raw', false],
  renderModuleVersion: [[1], 'raw', false],
  kindBindingLine: [[1], 'raw', false],
  renderModuleTestRun: [[1], 'raw', false],
  renderMcpServers: [[1], 'raw', false],
  renderMcpServerSaved: [[1], 'raw', false],
  renderMcpServerSwitched: [[1], 'raw', false],
  skillUsageLine: [[1], 'raw', false],
  renderSkills: [[1], 'raw', false],
  renderSkillSaved: [[1], 'raw', false],
  renderSkillSwitched: [[1], 'raw', false],
  renderSkillVersions: [[1], 'raw', false],
  renderSkillRestored: [[1], 'raw', false],
  renderSkillLocked: [[1], 'raw', false],
  renderAgentAttachments: [[1], 'raw', false],
  renderCliTools: [[1], 'raw', false],
  renderCliToolSaved: [[1], 'raw', false],
  renderAgentCliToolSet: [[1, 1], 'raw', false],
  renderAgentAttachmentSet: [[1, 1, 1], 'raw', false],
  renderSettings: [[1], 'raw', false],
  renderGuards: [[1], 'raw', false],
  renderSpend: [[1], 'raw', false],
  renderWorktrees: [[1], 'raw', false],
  renderRuntimes: [[1], 'raw', false],
  renderRuntimeDescription: [[1, 1], 'raw', false],
  renderCommentPosted: [[1], 'raw', false],
  renderCommentPinned: [[1], 'raw', false],
  renderItemUpdated: [[1], 'raw', false],
  renderMoved: [[1], 'raw', false],
  renderMovedToVersion: [[1], 'raw', false],
  renderDecided: [[1], 'raw', false],
  renderHeld: [[1], 'raw', false],
  renderResumed: [[1], 'raw', false],
  renderArchived: [[1], 'raw', false],
  renderRunCancelled: [[1], 'raw', false],
  renderPipelineProblems: [[1], 'raw', false],
  renderPipelineSaved: [[1], 'raw', false],
  renderSuggested: [[1], 'raw', false],
  renderPipelineVersions: [[1], 'raw', false],
  renderStepItemsMoved: [[1], 'raw', false],
  renderSettingsWritten: [[1], 'raw', false],
  renderGuardsWritten: [[1], 'raw', false],
  renderAgentSaved: [[1], 'raw', false],
  renderProjectWritten: [[1, 0], 'raw', false],
  renderRepositoryCreated: [[1], 'raw', false],
  renderWorkspaces: [[1], 'raw', false],
  renderWorkspaceCreated: [[1], 'raw', false],
  renderWorkspaceUpdated: [[1], 'raw', false],
  renderRepositoryUpdated: [[1], 'raw', false],
  renderJiraConnections: [[1], 'raw', false],
  renderJiraCheck: [[1], 'raw', false],
  renderJiraFields: [[1], 'raw', false],
  renderJiraStatuses: [[1], 'raw', false],
  renderJiraOutbox: [[1], 'raw', false],
  renderForgeDetection: [[1], 'raw', false],
  renderUpdateConflict: [[1], 'raw', false],
  agentJobTrigger: [[1], 'json', false],
  agentJob: [[1], 'json', false],
  renderJobs: [[1], 'raw', false],
  renderJob: [[1], 'raw', false],
  renderJobSaved: [[0, 1], 'raw', false],
  isVoidChannel: [[1], 'raw', false],
  inputSchemaFor: [[1], 'json', false],
}
const classes = {

}
const convert = result => result === 'json' ? decode : result === 'units' ? fromUnits : x => x
// An omitted structured argument is `undefined`, not a missing value.
const prepare = (a, structured) => Array.from({ length: Math.max(a.length, structured.length) }, (_, i) => structured[i] ? encode(a[i]) : a[i])
// Functions: [structured arguments, result kind, async].
for (const [name, [structured, result, isAsync]] of Object.entries(specs)) {
  const call = native[name]
  const out = convert(result)
  module.exports[name] = isAsync
    ? async (...a) => out(await call(...prepare(a, structured)))
    : (...a) => out(call(...prepare(a, structured)))
}
// Classes: a JS class around the native one, converting arguments and results.
const INNER = Symbol('native')
for (const [name, [ctor, methods]] of Object.entries(classes)) {
  const Native = native[name]
  const Wrapped = { [name]: class { constructor(...a) { this[INNER] = new Native(...prepare(a, ctor)) } } }[name]
  for (const [method, [structured, result]] of Object.entries(methods)) {
    const out = convert(result)
    Wrapped.prototype[method] = function (...a) { return out(this[INNER][method](...prepare(a, structured))) }
  }
  module.exports[name] = Wrapped
}

// The binary wire (see rust-anything's `wire.rs`): arguments are written into `wIn` and copied into
// wasm memory in one step; results are read where the Rust side left them.
let wIn = new Uint8Array(1 << 16), iv = new DataView(wIn.buffer), at = 0, p = 0
const mem = native.rustAnythingWireMemory()
let wOut = new Uint8Array(mem.buffer), ov = new DataView(mem.buffer)
const regrow = () => {}
// Growing wasm memory replaces its buffer: views are made again when that happened.
const views = () => {
  if (wOut.buffer !== mem.buffer) {
    wOut = new Uint8Array(mem.buffer)
    ov = new DataView(mem.buffer)
  }
}
const wireCall = fn => {
  const ptr = native.rustAnythingWireIn(at)
  views()
  wOut.set(wIn.subarray(0, at), ptr)
  if (fn(at) === 0xFFFFFFFF) return false
  views()
  p = native.rustAnythingWireOut()
  return true
}

const need = n => {
  if (at + n <= wIn.length) return
  const grown = new Uint8Array(Math.max(wIn.length * 2, at + n))
  grown.set(wIn)
  wIn = grown
  iv = new DataView(wIn.buffer)
  regrow()
}
const wU8 = v => { need(1); iv.setUint8(at++, v) }
const wU32 = v => { need(4); iv.setUint32(at, v, true); at += 4 }
const wF64 = v => { need(8); iv.setFloat64(at, v, true); at += 8 }
const wUnits = s => {
  need(4 + 2 * s.length)
  iv.setUint32(at, s.length, true)
  at += 4
  for (let i = 0; i < s.length; i++) { iv.setUint16(at, s.charCodeAt(i), true); at += 2 }
}
const wStr = s => { wU8(4); wUnits(s) }
const wDyn = v => {
  switch (typeof v) {
    case 'undefined': wU8(0); return true
    case 'boolean': wU8(v ? 3 : 2); return true
    case 'number': wU8(4); wF64(v); return true
    case 'string': wU8(5); wUnits(v); return true
    case 'object':
      if (v === null) { wU8(1); return true }
      if (Array.isArray(v)) {
        wU8(6); wU32(v.length)
        for (let i = 0; i < v.length; i++) if (!wDyn(v[i])) return false
        return true
      }
      if (Object.getPrototypeOf(v) !== Object.prototype && Object.getPrototypeOf(v) !== null) return false
      {
        const keys = Object.keys(v)
        wU8(7); wU32(keys.length)
        for (const k of keys) { wUnits(k); if (!wDyn(v[k])) return false }
        return true
      }
  }
  return false
}
const rU8 = () => ov.getUint8(p++)
const rU32 = () => { const v = ov.getUint32(p, true); p += 4; return v }
const rF64 = () => { const v = ov.getFloat64(p, true); p += 8; return v }
// ignoreBOM: a leading U+FEFF is part of the string, not a byte-order mark.
const utf16 = new TextDecoder('utf-16le', { ignoreBOM: true })
const rUnits = (wellFormed) => {
  const n = rU32()
  let s
  if (n > 24 && wellFormed) s = utf16.decode(wOut.subarray(p, p + 2 * n))
  else {
    s = ''
    for (let i = 0; i < n; i++) s += String.fromCharCode(ov.getUint16(p + 2 * i, true))
  }
  p += 2 * n
  return s
}
// Tag 1: a string from Rust (well-formed); 4: raw code units, lone surrogates included.
const rStr = () => rUnits(rU8() === 1)
const rDyn = () => {
  switch (rU8()) {
    case 0: return undefined
    case 1: return null
    case 2: return false
    case 3: return true
    case 4: return rF64()
    case 5: return rUnits(false)
    case 6: { const n = rU32(); const a = new Array(n); for (let i = 0; i < n; i++) a[i] = rDyn(); return a }
    case 7: { const n = rU32(); const o = {}; for (let i = 0; i < n; i++) { const k = rUnits(false); o[k] = rDyn() } return o }
  }
}

// `describeAgentRemoval`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.describeAgentRemoval
const call = native.describeAgentRemovalWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.describeAgentRemoval = function describeAgentRemoval (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `guideNamed`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.guideNamed
const call = native.guideNamedWire
const encode = (a0) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
return true
}
const decode = () => {
let t
{
const g0 = rU8()
if (g0 === 0) t = undefined
else if (g0 === 2) t = null
else {
{
const o1 = {}
const n1 = rU8()
for (let j1 = 0; j1 < n1; j1++) {
switch (rU8()) {
case 0: {
let v1
v1 = rStr()
o1["name"] = v1
break
}
case 1: {
let v1
v1 = rStr()
o1["title"] = v1
break
}
case 2: {
let v1
v1 = rStr()
o1["description"] = v1
break
}
case 3: {
let v1
v1 = rStr()
o1["body"] = v1
break
}
default: {
const k1 = rStr()
o1[k1] = rDyn()
}
}
}
t = o1
}
}
}
return t
}
module.exports.guideNamed = function guideNamed (a0) {
  if (illFormed(a0)) throw new TypeError('argument 1 of guideNamed has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `itemIdArgumentsOf`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.itemIdArgumentsOf
const call = native.itemIdArgumentsOfWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
if (rU8() === 0) t = null
else {
const n0 = rU32()
const a0 = new Array(n0)
for (let i0 = 0; i0 < n0; i0++) {
let v0
v0 = rStr()
a0[i0] = v0
}
t = a0
}
return t
}
module.exports.itemIdArgumentsOf = function itemIdArgumentsOf (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `withKeyAcceptingProperties`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.withKeyAcceptingProperties
const call = native.withKeyAcceptingPropertiesWire
const encode = (a0, a1) => {
at = 0
if (!wDyn(a0)) return false
if (!Array.isArray(a1)) return false
wU8(1)
wU32(a1.length)
for (let i0 = 0; i0 < a1.length; i0++) {
const v0 = a1[i0]
if (typeof v0 !== 'string') return false
wStr(v0)
}
return true
}
const decode = () => {
let t
if (rU8() === 0) t = null
else {
const n0 = rU32()
const o0 = {}
for (let i0 = 0; i0 < n0; i0++) {
const k0 = rStr()
let v0
v0 = rDyn()
o0[k0] = v0
}
t = o0
}
return t
}
module.exports.withKeyAcceptingProperties = function withKeyAcceptingProperties (a0, a1) {
  if (illFormed(a1)) throw new TypeError('argument 2 of withKeyAcceptingProperties has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `boundaryArguments`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.boundaryArguments
const call = native.boundaryArgumentsWire
const encode = (a0, a1) => {
at = 0
if (!wDyn(a0)) return false
if (typeof a1 !== 'string') return false
wStr(a1)
return true
}
const decode = () => {
let t
{
const o0 = {}
const n0 = rU8()
for (let j0 = 0; j0 < n0; j0++) {
switch (rU8()) {
case 0: {
let v0
v0 = rDyn()
o0["advertised"] = v0
break
}
case 1: {
let v0
v0 = rDyn()
o0["accepts"] = v0
break
}
case 2: {
let v0
v0 = rU8() === 1
o0["translated"] = v0
break
}
default: {
const k0 = rStr()
o0[k0] = rDyn()
}
}
}
t = o0
}
return t
}
module.exports.boundaryArguments = function boundaryArguments (a0, a1) {
  if (illFormed(a1)) throw new TypeError('argument 2 of boundaryArguments has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `toLegacyShape`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.toLegacyShape
const call = native.toLegacyShapeWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rDyn()
return t
}
module.exports.toLegacyShape = function toLegacyShape (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `narrowingKeysFor`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.narrowingKeysFor
const call = native.narrowingKeysForWire
const encode = (a0) => {
at = 0
if (a0 === undefined) {
wU8(0)
} else if (a0 === null) {
return false
wU8(2)
} else {
wU8(1)
if (typeof a0 !== 'string') return false
wStr(a0)
}
return true
}
const decode = () => {
let t
if (rU8() === 0) t = null
else {
const n0 = rU32()
const a0 = new Array(n0)
for (let i0 = 0; i0 < n0; i0++) {
let v0
v0 = rDyn()
a0[i0] = v0
}
t = a0
}
return t
}
module.exports.narrowingKeysFor = function narrowingKeysFor (a0) {
  if (illFormed(a0)) throw new TypeError('argument 1 of narrowingKeysFor has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `withNarrowingProperties`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.withNarrowingProperties
const call = native.withNarrowingPropertiesWire
const encode = (a0, a1) => {
at = 0
if (!wDyn(a0)) return false
if (a1 === undefined) {
wU8(0)
} else if (a1 === null) {
return false
wU8(2)
} else {
wU8(1)
if (typeof a1 !== 'string') return false
wStr(a1)
}
return true
}
const decode = () => {
let t
if (rU8() === 0) t = null
else {
const n0 = rU32()
const o0 = {}
for (let i0 = 0; i0 < n0; i0++) {
const k0 = rStr()
let v0
v0 = rDyn()
o0[k0] = v0
}
t = o0
}
return t
}
module.exports.withNarrowingProperties = function withNarrowingProperties (a0, a1) {
  if (illFormed(a1)) throw new TypeError('argument 2 of withNarrowingProperties has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `splitArguments`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.splitArguments
const call = native.splitArgumentsWire
const encode = (a0, a1) => {
at = 0
if (!wDyn(a0)) return false
if (!Array.isArray(a1)) return false
wU8(1)
wU32(a1.length)
for (let i0 = 0; i0 < a1.length; i0++) {
const v0 = a1[i0]
if (!wDyn(v0)) return false
}
return true
}
const decode = () => {
let t
t = rDyn()
return t
}
module.exports.splitArguments = function splitArguments (a0, a1) {
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `matches`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.matches
const call = native.matchesWire
const encode = (a0, a1) => {
at = 0
if (!wDyn(a0)) return false
if (!wDyn(a1)) return false
return true
}
const decode = () => {
let t
t = rU8() === 1
return t
}
module.exports.matches = function matches (a0, a1) {
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `narrowAnswer`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.narrowAnswer
const call = native.narrowAnswerWire
const encode = (a0, a1, a2) => {
at = 0
if (!wDyn(a0)) return false
if (a1 === undefined) {
wU8(0)
} else if (a1 === null) {
return false
wU8(2)
} else {
wU8(1)
if (typeof a1 !== 'string') return false
wStr(a1)
}
if (!wDyn(a2)) return false
return true
}
const decode = () => {
let t
{
const o0 = {}
const n0 = rU8()
for (let j0 = 0; j0 < n0; j0++) {
switch (rU8()) {
case 0: {
let v0
v0 = rStr()
o0["text"] = v0
break
}
case 1: {
let v0
if (rU8() === 0) v0 = null
else {
const n1 = rU32()
const o1 = {}
for (let i1 = 0; i1 < n1; i1++) {
const k1 = rStr()
let v1
v1 = rDyn()
o1[k1] = v1
}
v0 = o1
}
o0["data"] = v0
break
}
default: {
const k0 = rStr()
o0[k0] = rDyn()
}
}
}
t = o0
}
return t
}
module.exports.narrowAnswer = function narrowAnswer (a0, a1, a2) {
  if (illFormed(a1)) throw new TypeError('argument 2 of narrowAnswer has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 3 && encode(a0, a1, a2) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `answerSize`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.answerSize
const call = native.answerSizeWire
const encode = (a0, a1) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
if (!wDyn(a1)) return false
return true
}
const decode = () => {
let t
t = rF64()
return t
}
module.exports.answerSize = function answerSize (a0, a1) {
  if (illFormed(a0)) throw new TypeError('argument 1 of answerSize has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `withinBudget`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.withinBudget
const call = native.withinBudgetWire
const encode = (a0, a1, a2, a3) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
if (!wDyn(a1)) return false
if (a2 === undefined) {
wU8(0)
} else if (a2 === null) {
return false
wU8(2)
} else {
wU8(1)
if (typeof a2 !== 'string') return false
wStr(a2)
}
if (typeof a3 !== 'string') return false
wStr(a3)
return true
}
const decode = () => {
let t
{
const g0 = rU8()
if (g0 === 0) t = undefined
else if (g0 === 2) t = null
else {
{
const o1 = {}
const n1 = rU8()
for (let j1 = 0; j1 < n1; j1++) {
switch (rU8()) {
case 0: {
let v1
v1 = rStr()
o1["text"] = v1
break
}
case 1: {
let v1
if (rU8() === 0) v1 = null
else {
const n2 = rU32()
const o2 = {}
for (let i2 = 0; i2 < n2; i2++) {
const k2 = rStr()
let v2
v2 = rDyn()
o2[k2] = v2
}
v1 = o2
}
o1["data"] = v1
break
}
default: {
const k1 = rStr()
o1[k1] = rDyn()
}
}
}
t = o1
}
}
}
return t
}
module.exports.withinBudget = function withinBudget (a0, a1, a2, a3) {
  if (illFormed(a0)) throw new TypeError('argument 1 of withinBudget has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a2)) throw new TypeError('argument 3 of withinBudget has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a3)) throw new TypeError('argument 4 of withinBudget has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 4 && encode(a0, a1, a2, a3) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderProjects`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderProjects
const call = native.renderProjectsWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderProjects = function renderProjects (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderRepositories`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderRepositories
const call = native.renderRepositoriesWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderRepositories = function renderRepositories (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderCurrentView`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderCurrentView
const call = native.renderCurrentViewWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderCurrentView = function renderCurrentView (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderItems`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderItems
const call = native.renderItemsWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderItems = function renderItems (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderItem`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderItem
const call = native.renderItemWire
const encode = (a0, a1) => {
at = 0
if (!wDyn(a0)) return false
if (!wDyn(a1)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderItem = function renderItem (a0, a1) {
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderInbox`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderInbox
const call = native.renderInboxWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderInbox = function renderInbox (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderMessageHandled`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderMessageHandled
const call = native.renderMessageHandledWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderMessageHandled = function renderMessageHandled (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderRunEvents`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderRunEvents
const call = native.renderRunEventsWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderRunEvents = function renderRunEvents (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderRuns`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderRuns
const call = native.renderRunsWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderRuns = function renderRuns (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderRunSummary`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderRunSummary
const call = native.renderRunSummaryWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderRunSummary = function renderRunSummary (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderMemorySearch`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderMemorySearch
const call = native.renderMemorySearchWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderMemorySearch = function renderMemorySearch (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderMemoryEntry`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderMemoryEntry
const call = native.renderMemoryEntryWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderMemoryEntry = function renderMemoryEntry (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderMemoryConsolidations`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderMemoryConsolidations
const call = native.renderMemoryConsolidationsWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderMemoryConsolidations = function renderMemoryConsolidations (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderMemoryConsolidateNow`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderMemoryConsolidateNow
const call = native.renderMemoryConsolidateNowWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderMemoryConsolidateNow = function renderMemoryConsolidateNow (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderMemoryConsolidationRestored`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderMemoryConsolidationRestored
const call = native.renderMemoryConsolidationRestoredWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderMemoryConsolidationRestored = function renderMemoryConsolidationRestored (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderEngineStatus`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderEngineStatus
const call = native.renderEngineStatusWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderEngineStatus = function renderEngineStatus (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderAgents`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderAgents
const call = native.renderAgentsWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderAgents = function renderAgents (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderItemTypes`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderItemTypes
const call = native.renderItemTypesWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderItemTypes = function renderItemTypes (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderRegistry`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderRegistry
const call = native.renderRegistryWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderRegistry = function renderRegistry (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderPipelines`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderPipelines
const call = native.renderPipelinesWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderPipelines = function renderPipelines (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderPipeline`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderPipeline
const call = native.renderPipelineWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderPipeline = function renderPipeline (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderModules`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderModules
const call = native.renderModulesWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderModules = function renderModules (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderMachineSpecific`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderMachineSpecific
const call = native.renderMachineSpecificWire
const encode = (a0, a1) => {
at = 0
if (!Array.isArray(a0)) return false
wU8(1)
wU32(a0.length)
for (let i0 = 0; i0 < a0.length; i0++) {
const v0 = a0[i0]
if (!wDyn(v0)) return false
}
if (a1 === undefined) {
wU8(0)
} else if (a1 === null) {
return false
wU8(2)
} else {
wU8(1)
if (typeof a1 !== 'string') return false
wStr(a1)
}
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderMachineSpecific = function renderMachineSpecific (a0, a1) {
  if (illFormed(a1)) throw new TypeError('argument 2 of renderMachineSpecific has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderModuleTests`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderModuleTests
const call = native.renderModuleTestsWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderModuleTests = function renderModuleTests (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderModuleVersions`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderModuleVersions
const call = native.renderModuleVersionsWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderModuleVersions = function renderModuleVersions (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderModuleVersion`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderModuleVersion
const call = native.renderModuleVersionWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderModuleVersion = function renderModuleVersion (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `kindBindingLine`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.kindBindingLine
const call = native.kindBindingLineWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.kindBindingLine = function kindBindingLine (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderModuleTestRun`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderModuleTestRun
const call = native.renderModuleTestRunWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderModuleTestRun = function renderModuleTestRun (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderMcpServers`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderMcpServers
const call = native.renderMcpServersWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderMcpServers = function renderMcpServers (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderMcpServerSaved`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderMcpServerSaved
const call = native.renderMcpServerSavedWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderMcpServerSaved = function renderMcpServerSaved (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderMcpServerSwitched`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderMcpServerSwitched
const call = native.renderMcpServerSwitchedWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderMcpServerSwitched = function renderMcpServerSwitched (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `skillUsageLine`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.skillUsageLine
const call = native.skillUsageLineWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.skillUsageLine = function skillUsageLine (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderSkills`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderSkills
const call = native.renderSkillsWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderSkills = function renderSkills (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderSkillSaved`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderSkillSaved
const call = native.renderSkillSavedWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderSkillSaved = function renderSkillSaved (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderSkillSwitched`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderSkillSwitched
const call = native.renderSkillSwitchedWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderSkillSwitched = function renderSkillSwitched (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderSkillVersions`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderSkillVersions
const call = native.renderSkillVersionsWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderSkillVersions = function renderSkillVersions (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderSkillRestored`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderSkillRestored
const call = native.renderSkillRestoredWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderSkillRestored = function renderSkillRestored (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderSkillLocked`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderSkillLocked
const call = native.renderSkillLockedWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderSkillLocked = function renderSkillLocked (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderAgentAttachments`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderAgentAttachments
const call = native.renderAgentAttachmentsWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderAgentAttachments = function renderAgentAttachments (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderCliTools`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderCliTools
const call = native.renderCliToolsWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderCliTools = function renderCliTools (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderCliToolSaved`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderCliToolSaved
const call = native.renderCliToolSavedWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderCliToolSaved = function renderCliToolSaved (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderAgentCliToolSet`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderAgentCliToolSet
const call = native.renderAgentCliToolSetWire
const encode = (a0, a1) => {
at = 0
if (!wDyn(a0)) return false
if (a1 === undefined) {
return false
wU8(0)
} else if (a1 === null) {
wU8(2)
} else {
wU8(1)
if (!Array.isArray(a1)) return false
wU8(1)
wU32(a1.length)
for (let i0 = 0; i0 < a1.length; i0++) {
const v0 = a1[i0]
if (!wDyn(v0)) return false
}
}
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderAgentCliToolSet = function renderAgentCliToolSet (a0, a1) {
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderAgentAttachmentSet`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderAgentAttachmentSet
const call = native.renderAgentAttachmentSetWire
const encode = (a0, a1, a2) => {
at = 0
if (!wDyn(a0)) return false
if (a1 === undefined) {
return false
wU8(0)
} else if (a1 === null) {
wU8(2)
} else {
wU8(1)
if (!Array.isArray(a1)) return false
wU8(1)
wU32(a1.length)
for (let i0 = 0; i0 < a1.length; i0++) {
const v0 = a1[i0]
if (!wDyn(v0)) return false
}
}
if (a2 === undefined) {
return false
wU8(0)
} else if (a2 === null) {
wU8(2)
} else {
wU8(1)
if (!Array.isArray(a2)) return false
wU8(1)
wU32(a2.length)
for (let i0 = 0; i0 < a2.length; i0++) {
const v0 = a2[i0]
if (!wDyn(v0)) return false
}
}
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderAgentAttachmentSet = function renderAgentAttachmentSet (a0, a1, a2) {
  try {
    if (arguments.length <= 3 && encode(a0, a1, a2) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderSettings`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderSettings
const call = native.renderSettingsWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderSettings = function renderSettings (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderGuards`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderGuards
const call = native.renderGuardsWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderGuards = function renderGuards (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderSpend`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderSpend
const call = native.renderSpendWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderSpend = function renderSpend (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderWorktrees`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderWorktrees
const call = native.renderWorktreesWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderWorktrees = function renderWorktrees (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderRuntimes`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderRuntimes
const call = native.renderRuntimesWire
const encode = (a0) => {
at = 0
if (!Array.isArray(a0)) return false
wU8(1)
wU32(a0.length)
for (let i0 = 0; i0 < a0.length; i0++) {
const v0 = a0[i0]
if (v0 === null || typeof v0 !== 'object' || Array.isArray(v0)) return false
{
const at1 = at
wU8(0)
let n1 = 0, r1 = 0
for (const k1 in v0) {
switch (k1) {
case "provider": {
wU8(0)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "runtime": {
wU8(1)
const f1 = v0[k1]
if (!wDyn(f1)) return false
break
}
default: return false
}
if (++n1 > 255) return false
}
if (r1 !== 1) return false
iv.setUint8(at1, n1)
}
}
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderRuntimes = function renderRuntimes (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderRuntimeDescription`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderRuntimeDescription
const call = native.renderRuntimeDescriptionWire
const encode = (a0, a1) => {
at = 0
if (!wDyn(a0)) return false
if (!wDyn(a1)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderRuntimeDescription = function renderRuntimeDescription (a0, a1) {
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderCommentPosted`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderCommentPosted
const call = native.renderCommentPostedWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderCommentPosted = function renderCommentPosted (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderCommentPinned`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderCommentPinned
const call = native.renderCommentPinnedWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderCommentPinned = function renderCommentPinned (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderItemUpdated`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderItemUpdated
const call = native.renderItemUpdatedWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderItemUpdated = function renderItemUpdated (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderMoved`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderMoved
const call = native.renderMovedWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderMoved = function renderMoved (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderMovedToVersion`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderMovedToVersion
const call = native.renderMovedToVersionWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderMovedToVersion = function renderMovedToVersion (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderDecided`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderDecided
const call = native.renderDecidedWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderDecided = function renderDecided (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderHeld`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderHeld
const call = native.renderHeldWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderHeld = function renderHeld (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderResumed`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderResumed
const call = native.renderResumedWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderResumed = function renderResumed (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderArchived`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderArchived
const call = native.renderArchivedWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderArchived = function renderArchived (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderRunCancelled`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderRunCancelled
const call = native.renderRunCancelledWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderRunCancelled = function renderRunCancelled (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderPipelineProblems`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderPipelineProblems
const call = native.renderPipelineProblemsWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderPipelineProblems = function renderPipelineProblems (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderPipelineSaved`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderPipelineSaved
const call = native.renderPipelineSavedWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderPipelineSaved = function renderPipelineSaved (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderSuggested`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderSuggested
const call = native.renderSuggestedWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderSuggested = function renderSuggested (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderPipelineVersions`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderPipelineVersions
const call = native.renderPipelineVersionsWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderPipelineVersions = function renderPipelineVersions (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderStepItemsMoved`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderStepItemsMoved
const call = native.renderStepItemsMovedWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderStepItemsMoved = function renderStepItemsMoved (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderSettingsWritten`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderSettingsWritten
const call = native.renderSettingsWrittenWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderSettingsWritten = function renderSettingsWritten (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderGuardsWritten`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderGuardsWritten
const call = native.renderGuardsWrittenWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderGuardsWritten = function renderGuardsWritten (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderAgentSaved`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderAgentSaved
const call = native.renderAgentSavedWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderAgentSaved = function renderAgentSaved (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderProjectWritten`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderProjectWritten
const call = native.renderProjectWrittenWire
const encode = (a0, a1) => {
at = 0
if (!wDyn(a0)) return false
if (typeof a1 !== 'string') return false
wStr(a1)
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderProjectWritten = function renderProjectWritten (a0, a1) {
  if (illFormed(a1)) throw new TypeError('argument 2 of renderProjectWritten has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderRepositoryCreated`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderRepositoryCreated
const call = native.renderRepositoryCreatedWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderRepositoryCreated = function renderRepositoryCreated (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderWorkspaces`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderWorkspaces
const call = native.renderWorkspacesWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderWorkspaces = function renderWorkspaces (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderWorkspaceCreated`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderWorkspaceCreated
const call = native.renderWorkspaceCreatedWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderWorkspaceCreated = function renderWorkspaceCreated (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderWorkspaceUpdated`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderWorkspaceUpdated
const call = native.renderWorkspaceUpdatedWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderWorkspaceUpdated = function renderWorkspaceUpdated (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderRepositoryUpdated`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderRepositoryUpdated
const call = native.renderRepositoryUpdatedWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderRepositoryUpdated = function renderRepositoryUpdated (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderJiraConnections`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderJiraConnections
const call = native.renderJiraConnectionsWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderJiraConnections = function renderJiraConnections (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderJiraCheck`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderJiraCheck
const call = native.renderJiraCheckWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderJiraCheck = function renderJiraCheck (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderJiraFields`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderJiraFields
const call = native.renderJiraFieldsWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderJiraFields = function renderJiraFields (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderJiraStatuses`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderJiraStatuses
const call = native.renderJiraStatusesWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderJiraStatuses = function renderJiraStatuses (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderJiraOutbox`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderJiraOutbox
const call = native.renderJiraOutboxWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderJiraOutbox = function renderJiraOutbox (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderForgeDetection`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderForgeDetection
const call = native.renderForgeDetectionWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderForgeDetection = function renderForgeDetection (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderUpdateConflict`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderUpdateConflict
const call = native.renderUpdateConflictWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderUpdateConflict = function renderUpdateConflict (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `agentJobTrigger`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.agentJobTrigger
const call = native.agentJobTriggerWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rDyn()
return t
}
module.exports.agentJobTrigger = function agentJobTrigger (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `agentJob`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.agentJob
const call = native.agentJobWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rDyn()
return t
}
module.exports.agentJob = function agentJob (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderJobs`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderJobs
const call = native.renderJobsWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderJobs = function renderJobs (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderJob`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderJob
const call = native.renderJobWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderJob = function renderJob (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `renderJobSaved`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.renderJobSaved
const call = native.renderJobSavedWire
const encode = (a0, a1) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
if (!wDyn(a1)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.renderJobSaved = function renderJobSaved (a0, a1) {
  if (illFormed(a0)) throw new TypeError('argument 1 of renderJobSaved has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `isVoidChannel`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.isVoidChannel
const call = native.isVoidChannelWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rU8() === 1
return t
}
module.exports.isVoidChannel = function isVoidChannel (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `inputSchemaFor`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.inputSchemaFor
const call = native.inputSchemaForWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
if (rU8() === 0) t = null
else {
const n0 = rU32()
const o0 = {}
for (let i0 = 0; i0 < n0; i0++) {
const k0 = rStr()
let v0
v0 = rDyn()
o0[k0] = v0
}
t = o0
}
return t
}
module.exports.inputSchemaFor = function inputSchemaFor (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}
const guards = {
  advertisedSpelling: [false, [0]],
  approvalWithdrawnNote: [false, []],
}
const JS_ERRORS = /^(TypeError|RangeError|SyntaxError|ReferenceError|URIError|EvalError): ([\s\S]*)$/
const jsError = e => {
  const message = typeof e?.message === 'string' ? e.message : ''
  const typed = JS_ERRORS.exec(message)
  if (typed) return new globalThis[typed[1]](typed[2])
  if (/Expected$/.test(e?.code)) return Object.assign(new TypeError(message), { code: e.code })
  if (message.startsWith('Rust panic:')) e.code = 'RUST_PANIC'
  return e
}
const illFormed = v => typeof v === 'string' ? !v.isWellFormed() : Array.isArray(v) && v.some(illFormed)
for (const [name, [isAsync, strings]] of Object.entries(guards)) {
  const f = module.exports[name]
  if (typeof f !== 'function') continue
  const check = a => {
    for (const i of strings) {
      if (illFormed(a[i])) throw new TypeError(`argument ${i + 1} of ${name} has a lone surrogate, which a Rust String cannot hold`)
    }
  }
  module.exports[name] = isAsync
    ? { [name]: async function (...a) { check(a); try { return await f(...a) } catch (e) { throw jsError(e) } } }[name]
    : { [name]: function (...a) { check(a); try { return f(...a) } catch (e) { throw jsError(e) } } }[name]
}
