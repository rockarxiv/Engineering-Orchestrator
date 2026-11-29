// Loads the wasm-bindgen (nodejs target) output built by `rust-anything build`.
const native = require('./pkg/desktop_supervisor_rs.js')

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
  gateRefusalLine: [[1], 'raw', false],
  touchesHoldLine: [[1], 'raw', false],
  gateWords: [[1], 'raw', false],
  blockerWords: [[1], 'json', false],
  unrunnableStepNote: [[0, 1], 'raw', false],
  rerunRefusal: [[1, 1], 'raw', false],
  pullRequestHoldNote: [[0, 1], 'raw', false],
  touchesHoldNote: [[0, 1], 'raw', false],
  archivedAgentRefusal: [[1, 0], 'raw', false],
  outOfProjectMentionRefusal: [[1], 'raw', false],
  outOfProjectDispatchRefusal: [[1], 'raw', false],
  outOfProjectRecoveryNote: [[1, 0, 0], 'raw', false],
  mentionDepthRefusal: [[1], 'raw', false],
  resumeOutlook: [[0, 1], 'raw', false],
  blockedByActiveRunRefusal: [[0, 1], 'raw', false],
  runtimeOf: [[1], 'json', false],
  runtimeLabel: [[1], 'raw', false],
  runtimeHoldNote: [[1], 'raw', false],
  runtimeSignInStopNote: [[1, 0], 'raw', false],
  toldOfRuntimeHold: [[0, 1], 'raw', false],
  runtimeSignInMessage: [[1], 'json', false],
  runtimeLimitHoldPrefix: [[1], 'raw', false],
  runtimeLimitHoldNote: [[1, 1, 0], 'raw', false],
  runtimeLimitStopNote: [[1, 0], 'raw', false],
  runtimeLimitMessage: [[1], 'json', false],
  humanCommentsSince: [[1, 1], 'json', false],
  lastRunOf: [[1, 1], 'json', false],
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

// `gateRefusalLine`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.gateRefusalLine
const call = native.gateRefusalLineWire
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
module.exports.gateRefusalLine = function gateRefusalLine (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `touchesHoldLine`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.touchesHoldLine
const call = native.touchesHoldLineWire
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
module.exports.touchesHoldLine = function touchesHoldLine (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `gateWords`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.gateWords
const call = native.gateWordsWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
{
const g0 = rU8()
if (g0 === 0) t = undefined
else if (g0 === 2) t = null
else {
t = rStr()
}
}
return t
}
module.exports.gateWords = function gateWords (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `blockerWords`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.blockerWords
const call = native.blockerWordsWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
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
o0["condition"] = v0
break
}
case 1: {
let v0
v0 = rStr()
o0["fix"] = v0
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
module.exports.blockerWords = function blockerWords (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `unrunnableStepNote`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.unrunnableStepNote
const call = native.unrunnableStepNoteWire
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
module.exports.unrunnableStepNote = function unrunnableStepNote (a0, a1) {
  if (illFormed(a0)) throw new TypeError('argument 1 of unrunnableStepNote has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `rerunRefusal`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.rerunRefusal
const call = native.rerunRefusalWire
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
module.exports.rerunRefusal = function rerunRefusal (a0, a1) {
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `pullRequestHoldNote`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.pullRequestHoldNote
const call = native.pullRequestHoldNoteWire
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
module.exports.pullRequestHoldNote = function pullRequestHoldNote (a0, a1) {
  if (illFormed(a0)) throw new TypeError('argument 1 of pullRequestHoldNote has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `touchesHoldNote`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.touchesHoldNote
const call = native.touchesHoldNoteWire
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
module.exports.touchesHoldNote = function touchesHoldNote (a0, a1) {
  if (illFormed(a0)) throw new TypeError('argument 1 of touchesHoldNote has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `archivedAgentRefusal`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.archivedAgentRefusal
const call = native.archivedAgentRefusalWire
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
module.exports.archivedAgentRefusal = function archivedAgentRefusal (a0, a1) {
  if (illFormed(a1)) throw new TypeError('argument 2 of archivedAgentRefusal has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `outOfProjectMentionRefusal`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.outOfProjectMentionRefusal
const call = native.outOfProjectMentionRefusalWire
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
module.exports.outOfProjectMentionRefusal = function outOfProjectMentionRefusal (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `outOfProjectDispatchRefusal`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.outOfProjectDispatchRefusal
const call = native.outOfProjectDispatchRefusalWire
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
module.exports.outOfProjectDispatchRefusal = function outOfProjectDispatchRefusal (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `outOfProjectRecoveryNote`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.outOfProjectRecoveryNote
const call = native.outOfProjectRecoveryNoteWire
const encode = (a0, a1, a2) => {
at = 0
if (!wDyn(a0)) return false
if (typeof a1 !== 'string') return false
wStr(a1)
if (typeof a2 !== 'string') return false
wStr(a2)
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.outOfProjectRecoveryNote = function outOfProjectRecoveryNote (a0, a1, a2) {
  if (illFormed(a1)) throw new TypeError('argument 2 of outOfProjectRecoveryNote has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a2)) throw new TypeError('argument 3 of outOfProjectRecoveryNote has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 3 && encode(a0, a1, a2) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `mentionDepthRefusal`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.mentionDepthRefusal
const call = native.mentionDepthRefusalWire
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
module.exports.mentionDepthRefusal = function mentionDepthRefusal (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `resumeOutlook`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.resumeOutlook
const call = native.resumeOutlookWire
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
module.exports.resumeOutlook = function resumeOutlook (a0, a1) {
  if (illFormed(a0)) throw new TypeError('argument 1 of resumeOutlook has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `blockedByActiveRunRefusal`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.blockedByActiveRunRefusal
const call = native.blockedByActiveRunRefusalWire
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
module.exports.blockedByActiveRunRefusal = function blockedByActiveRunRefusal (a0, a1) {
  if (illFormed(a0)) throw new TypeError('argument 1 of blockedByActiveRunRefusal has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `runtimeOf`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.runtimeOf
const call = native.runtimeOfWire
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
module.exports.runtimeOf = function runtimeOf (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `runtimeLabel`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.runtimeLabel
const call = native.runtimeLabelWire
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
module.exports.runtimeLabel = function runtimeLabel (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `runtimeHoldNote`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.runtimeHoldNote
const call = native.runtimeHoldNoteWire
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
module.exports.runtimeHoldNote = function runtimeHoldNote (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `runtimeSignInStopNote`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.runtimeSignInStopNote
const call = native.runtimeSignInStopNoteWire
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
module.exports.runtimeSignInStopNote = function runtimeSignInStopNote (a0, a1) {
  if (illFormed(a1)) throw new TypeError('argument 2 of runtimeSignInStopNote has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `toldOfRuntimeHold`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.toldOfRuntimeHold
const call = native.toldOfRuntimeHoldWire
const encode = (a0, a1) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
if (!wDyn(a1)) return false
return true
}
const decode = () => {
let t
t = rU8() === 1
return t
}
module.exports.toldOfRuntimeHold = function toldOfRuntimeHold (a0, a1) {
  if (illFormed(a0)) throw new TypeError('argument 1 of toldOfRuntimeHold has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `runtimeSignInMessage`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.runtimeSignInMessage
const call = native.runtimeSignInMessageWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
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
o0["body"] = v0
break
}
case 1: {
let v0
if (rU8() === 0) v0 = null
else {
const n1 = rU32()
const a1 = new Array(n1)
for (let i1 = 0; i1 < n1; i1++) {
let v1
v1 = rDyn()
a1[i1] = v1
}
v0 = a1
}
o0["options"] = v0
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
module.exports.runtimeSignInMessage = function runtimeSignInMessage (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `runtimeLimitHoldPrefix`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.runtimeLimitHoldPrefix
const call = native.runtimeLimitHoldPrefixWire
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
module.exports.runtimeLimitHoldPrefix = function runtimeLimitHoldPrefix (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `runtimeLimitHoldNote`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.runtimeLimitHoldNote
const call = native.runtimeLimitHoldNoteWire
const encode = (a0, a1, a2) => {
at = 0
if (!wDyn(a0)) return false
if (!wDyn(a1)) return false
if (typeof a2 !== 'number') return false
wF64(a2)
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.runtimeLimitHoldNote = function runtimeLimitHoldNote (a0, a1, a2) {
  try {
    if (arguments.length <= 3 && encode(a0, a1, a2) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `runtimeLimitStopNote`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.runtimeLimitStopNote
const call = native.runtimeLimitStopNoteWire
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
module.exports.runtimeLimitStopNote = function runtimeLimitStopNote (a0, a1) {
  if (illFormed(a1)) throw new TypeError('argument 2 of runtimeLimitStopNote has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `runtimeLimitMessage`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.runtimeLimitMessage
const call = native.runtimeLimitMessageWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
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
o0["body"] = v0
break
}
case 1: {
let v0
if (rU8() === 0) v0 = null
else {
const n1 = rU32()
const a1 = new Array(n1)
for (let i1 = 0; i1 < n1; i1++) {
let v1
v1 = rDyn()
a1[i1] = v1
}
v0 = a1
}
o0["options"] = v0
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
module.exports.runtimeLimitMessage = function runtimeLimitMessage (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `humanCommentsSince`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.humanCommentsSince
const call = native.humanCommentsSinceWire
const encode = (a0, a1) => {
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
case "id": {
wU8(0)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "itemId": {
wU8(1)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "authorType": {
wU8(2)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "authorId": {
wU8(3)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'string') return false
wStr(f1)
}
break
}
case "runId": {
wU8(4)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'string') return false
wStr(f1)
}
break
}
case "parentId": {
wU8(5)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'string') return false
wStr(f1)
}
break
}
case "body": {
wU8(6)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "kind": {
wU8(7)
const f1 = v0[k1]
if (!wDyn(f1)) return false
break
}
case "options": {
wU8(8)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (!Array.isArray(f1)) return false
wU8(1)
wU32(f1.length)
for (let i2 = 0; i2 < f1.length; i2++) {
const v2 = f1[i2]
if (!wDyn(v2)) return false
}
}
break
}
case "attachments": {
wU8(9)
const f1 = v0[k1]
if (f1 === undefined) {
wU8(0)
} else if (f1 === null) {
return false
wU8(2)
} else {
wU8(1)
if (!Array.isArray(f1)) return false
wU8(1)
wU32(f1.length)
for (let i2 = 0; i2 < f1.length; i2++) {
const v2 = f1[i2]
if (v2 === null || typeof v2 !== 'object' || Array.isArray(v2)) return false
{
const at3 = at
wU8(0)
let n3 = 0, r3 = 0
for (const k3 in v2) {
switch (k3) {
case "id": {
wU8(0)
const f3 = v2[k3]
if (!wDyn(f3)) return false
break
}
case "itemId": {
wU8(1)
const f3 = v2[k3]
if (!wDyn(f3)) return false
break
}
case "commentId": {
wU8(2)
const f3 = v2[k3]
if (!wDyn(f3)) return false
break
}
case "kind": {
wU8(3)
r3++
const f3 = v2[k3]
if (typeof f3 !== 'string') return false
wStr(f3)
break
}
case "path": {
wU8(4)
r3++
const f3 = v2[k3]
if (typeof f3 !== 'string') return false
wStr(f3)
break
}
case "name": {
wU8(5)
r3++
const f3 = v2[k3]
if (typeof f3 !== 'string') return false
wStr(f3)
break
}
case "mimeType": {
wU8(6)
r3++
const f3 = v2[k3]
if (typeof f3 !== 'string') return false
wStr(f3)
break
}
case "size": {
wU8(7)
r3++
const f3 = v2[k3]
if (typeof f3 !== 'number') return false
wF64(f3)
break
}
case "origin": {
wU8(8)
const f3 = v2[k3]
if (f3 === undefined) {
wU8(0)
} else if (f3 === null) {
return false
wU8(2)
} else {
wU8(1)
if (typeof f3 !== 'string') return false
wStr(f3)
}
break
}
case "synchronizationState": {
wU8(9)
const f3 = v2[k3]
if (f3 === undefined) {
wU8(0)
} else if (f3 === null) {
return false
wU8(2)
} else {
wU8(1)
if (typeof f3 !== 'string') return false
wStr(f3)
}
break
}
default: return false
}
if (++n3 > 255) return false
}
if (r3 !== 5) return false
iv.setUint8(at3, n3)
}
}
}
break
}
case "pinned": {
wU8(10)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'boolean') return false
wU8(f1 ? 1 : 0)
break
}
case "jiraCommentId": {
wU8(11)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'string') return false
wStr(f1)
}
break
}
case "createdAt": {
wU8(12)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'number') return false
wF64(f1)
break
}
default: return false
}
if (++n1 > 255) return false
}
if (r1 !== 11) return false
iv.setUint8(at1, n1)
}
}
if (!wDyn(a1)) return false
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
{
const o1 = {}
const n1 = rU8()
for (let j1 = 0; j1 < n1; j1++) {
switch (rU8()) {
case 0: {
let v1
v1 = rStr()
o1["id"] = v1
break
}
case 1: {
let v1
v1 = rStr()
o1["itemId"] = v1
break
}
case 2: {
let v1
v1 = rStr()
o1["authorType"] = v1
break
}
case 3: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rStr()
}
}
o1["authorId"] = v1
break
}
case 4: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rStr()
}
}
o1["runId"] = v1
break
}
case 5: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rStr()
}
}
o1["parentId"] = v1
break
}
case 6: {
let v1
v1 = rStr()
o1["body"] = v1
break
}
case 7: {
let v1
v1 = rDyn()
o1["kind"] = v1
break
}
case 8: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
if (rU8() === 0) v1 = null
else {
const n3 = rU32()
const a3 = new Array(n3)
for (let i3 = 0; i3 < n3; i3++) {
let v3
v3 = rDyn()
a3[i3] = v3
}
v1 = a3
}
}
}
o1["options"] = v1
break
}
case 9: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
if (rU8() === 0) v1 = null
else {
const n3 = rU32()
const a3 = new Array(n3)
for (let i3 = 0; i3 < n3; i3++) {
let v3
{
const o4 = {}
const n4 = rU8()
for (let j4 = 0; j4 < n4; j4++) {
switch (rU8()) {
case 0: {
let v4
v4 = rDyn()
o4["id"] = v4
break
}
case 1: {
let v4
v4 = rDyn()
o4["itemId"] = v4
break
}
case 2: {
let v4
v4 = rDyn()
o4["commentId"] = v4
break
}
case 3: {
let v4
v4 = rStr()
o4["kind"] = v4
break
}
case 4: {
let v4
v4 = rStr()
o4["path"] = v4
break
}
case 5: {
let v4
v4 = rStr()
o4["name"] = v4
break
}
case 6: {
let v4
v4 = rStr()
o4["mimeType"] = v4
break
}
case 7: {
let v4
v4 = rF64()
o4["size"] = v4
break
}
case 8: {
let v4
{
const g5 = rU8()
if (g5 === 0) v4 = undefined
else if (g5 === 2) v4 = null
else {
v4 = rStr()
}
}
o4["origin"] = v4
break
}
case 9: {
let v4
{
const g5 = rU8()
if (g5 === 0) v4 = undefined
else if (g5 === 2) v4 = null
else {
v4 = rStr()
}
}
o4["synchronizationState"] = v4
break
}
default: {
const k4 = rStr()
o4[k4] = rDyn()
}
}
}
v3 = o4
}
a3[i3] = v3
}
v1 = a3
}
}
}
o1["attachments"] = v1
break
}
case 10: {
let v1
v1 = rU8() === 1
o1["pinned"] = v1
break
}
case 11: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rStr()
}
}
o1["jiraCommentId"] = v1
break
}
case 12: {
let v1
v1 = rF64()
o1["createdAt"] = v1
break
}
default: {
const k1 = rStr()
o1[k1] = rDyn()
}
}
}
v0 = o1
}
a0[i0] = v0
}
t = a0
}
return t
}
module.exports.humanCommentsSince = function humanCommentsSince (a0, a1) {
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `lastRunOf`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.lastRunOf
const call = native.lastRunOfWire
const encode = (a0, a1) => {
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
case "id": {
wU8(0)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "itemId": {
wU8(1)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "agentId": {
wU8(2)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'string') return false
wStr(f1)
}
break
}
case "action": {
wU8(3)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "stepId": {
wU8(4)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'string') return false
wStr(f1)
}
break
}
case "status": {
wU8(5)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "threadId": {
wU8(6)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'string') return false
wStr(f1)
}
break
}
case "provider": {
wU8(7)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'string') return false
wStr(f1)
}
break
}
case "runtimeSource": {
wU8(8)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'string') return false
wStr(f1)
}
break
}
case "instructionsHash": {
wU8(9)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'string') return false
wStr(f1)
}
break
}
case "agentAttachmentsHash": {
wU8(10)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'string') return false
wStr(f1)
}
break
}
case "itemFilesHash": {
wU8(11)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'string') return false
wStr(f1)
}
break
}
case "threadLost": {
wU8(12)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'boolean') return false
wU8(f1 ? 1 : 0)
break
}
case "interruption": {
wU8(13)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'string') return false
wStr(f1)
}
break
}
case "cwd": {
wU8(14)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'string') return false
wStr(f1)
}
break
}
case "pid": {
wU8(15)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'number') return false
wF64(f1)
}
break
}
case "initiationId": {
wU8(16)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'string') return false
wStr(f1)
}
break
}
case "attempt": {
wU8(17)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'number') return false
wF64(f1)
break
}
case "result": {
wU8(18)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (f1 === null || typeof f1 !== 'object' || Array.isArray(f1)) return false
{
const k2 = Object.keys(f1)
wU8(1)
wU32(k2.length)
for (const key2 of k2) {
wStr(key2)
const v2 = f1[key2]
if (!wDyn(v2)) return false
}
}
}
break
}
case "verification": {
wU8(19)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (f1 === null || typeof f1 !== 'object' || Array.isArray(f1)) return false
{
const k2 = Object.keys(f1)
wU8(1)
wU32(k2.length)
for (const key2 of k2) {
wStr(key2)
const v2 = f1[key2]
if (!wDyn(v2)) return false
}
}
}
break
}
case "checks": {
wU8(20)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (!Array.isArray(f1)) return false
wU8(1)
wU32(f1.length)
for (let i2 = 0; i2 < f1.length; i2++) {
const v2 = f1[i2]
if (v2 === null || typeof v2 !== 'object' || Array.isArray(v2)) return false
{
const at3 = at
wU8(0)
let n3 = 0, r3 = 0
for (const k3 in v2) {
switch (k3) {
case "key": {
wU8(0)
const f3 = v2[k3]
if (!wDyn(f3)) return false
break
}
case "passed": {
wU8(1)
const f3 = v2[k3]
if (!wDyn(f3)) return false
break
}
case "describes": {
wU8(2)
const f3 = v2[k3]
if (!wDyn(f3)) return false
break
}
default: return false
}
if (++n3 > 255) return false
}
if (r3 !== 0) return false
iv.setUint8(at3, n3)
}
}
}
break
}
case "error": {
wU8(21)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'string') return false
wStr(f1)
}
break
}
case "tokensIn": {
wU8(22)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'number') return false
wF64(f1)
}
break
}
case "tokensOut": {
wU8(23)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'number') return false
wF64(f1)
}
break
}
case "cacheReadTokens": {
wU8(24)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'number') return false
wF64(f1)
}
break
}
case "cacheWriteTokens": {
wU8(25)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'number') return false
wF64(f1)
}
break
}
case "turns": {
wU8(26)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'number') return false
wF64(f1)
}
break
}
case "turnsScope": {
wU8(27)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'string') return false
wStr(f1)
}
break
}
case "costCents": {
wU8(28)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'number') return false
wF64(f1)
}
break
}
case "startedAt": {
wU8(29)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'number') return false
wF64(f1)
}
break
}
case "endedAt": {
wU8(30)
r1++
const f1 = v0[k1]
if (f1 === undefined) {
return false
wU8(0)
} else if (f1 === null) {
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'number') return false
wF64(f1)
}
break
}
case "dryRun": {
wU8(31)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'boolean') return false
wU8(f1 ? 1 : 0)
break
}
case "updatedAt": {
wU8(32)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'number') return false
wF64(f1)
break
}
default: return false
}
if (++n1 > 255) return false
}
if (r1 !== 33) return false
iv.setUint8(at1, n1)
}
}
if (!wDyn(a1)) return false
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
o1["id"] = v1
break
}
case 1: {
let v1
v1 = rStr()
o1["itemId"] = v1
break
}
case 2: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rStr()
}
}
o1["agentId"] = v1
break
}
case 3: {
let v1
v1 = rStr()
o1["action"] = v1
break
}
case 4: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rStr()
}
}
o1["stepId"] = v1
break
}
case 5: {
let v1
v1 = rStr()
o1["status"] = v1
break
}
case 6: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rStr()
}
}
o1["threadId"] = v1
break
}
case 7: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rStr()
}
}
o1["provider"] = v1
break
}
case 8: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rStr()
}
}
o1["runtimeSource"] = v1
break
}
case 9: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rStr()
}
}
o1["instructionsHash"] = v1
break
}
case 10: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rStr()
}
}
o1["agentAttachmentsHash"] = v1
break
}
case 11: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rStr()
}
}
o1["itemFilesHash"] = v1
break
}
case 12: {
let v1
v1 = rU8() === 1
o1["threadLost"] = v1
break
}
case 13: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rStr()
}
}
o1["interruption"] = v1
break
}
case 14: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rStr()
}
}
o1["cwd"] = v1
break
}
case 15: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rF64()
}
}
o1["pid"] = v1
break
}
case 16: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rStr()
}
}
o1["initiationId"] = v1
break
}
case 17: {
let v1
v1 = rF64()
o1["attempt"] = v1
break
}
case 18: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
if (rU8() === 0) v1 = null
else {
const n3 = rU32()
const o3 = {}
for (let i3 = 0; i3 < n3; i3++) {
const k3 = rStr()
let v3
v3 = rDyn()
o3[k3] = v3
}
v1 = o3
}
}
}
o1["result"] = v1
break
}
case 19: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
if (rU8() === 0) v1 = null
else {
const n3 = rU32()
const o3 = {}
for (let i3 = 0; i3 < n3; i3++) {
const k3 = rStr()
let v3
v3 = rDyn()
o3[k3] = v3
}
v1 = o3
}
}
}
o1["verification"] = v1
break
}
case 20: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
if (rU8() === 0) v1 = null
else {
const n3 = rU32()
const a3 = new Array(n3)
for (let i3 = 0; i3 < n3; i3++) {
let v3
{
const o4 = {}
const n4 = rU8()
for (let j4 = 0; j4 < n4; j4++) {
switch (rU8()) {
case 0: {
let v4
v4 = rDyn()
o4["key"] = v4
break
}
case 1: {
let v4
v4 = rDyn()
o4["passed"] = v4
break
}
case 2: {
let v4
v4 = rDyn()
o4["describes"] = v4
break
}
default: {
const k4 = rStr()
o4[k4] = rDyn()
}
}
}
v3 = o4
}
a3[i3] = v3
}
v1 = a3
}
}
}
o1["checks"] = v1
break
}
case 21: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rStr()
}
}
o1["error"] = v1
break
}
case 22: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rF64()
}
}
o1["tokensIn"] = v1
break
}
case 23: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rF64()
}
}
o1["tokensOut"] = v1
break
}
case 24: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rF64()
}
}
o1["cacheReadTokens"] = v1
break
}
case 25: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rF64()
}
}
o1["cacheWriteTokens"] = v1
break
}
case 26: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rF64()
}
}
o1["turns"] = v1
break
}
case 27: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rStr()
}
}
o1["turnsScope"] = v1
break
}
case 28: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rF64()
}
}
o1["costCents"] = v1
break
}
case 29: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rF64()
}
}
o1["startedAt"] = v1
break
}
case 30: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rF64()
}
}
o1["endedAt"] = v1
break
}
case 31: {
let v1
v1 = rU8() === 1
o1["dryRun"] = v1
break
}
case 32: {
let v1
v1 = rF64()
o1["updatedAt"] = v1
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
module.exports.lastRunOf = function lastRunOf (a0, a1) {
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}
const guards = {
  attemptLimitStop: [false, [1]],
  isAttemptLimitStop: [false, [0]],
  stoppedByHandNote: [false, [0, 1]],
  signInStopError: [false, [0]],
  isSignInStop: [false, [0]],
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
