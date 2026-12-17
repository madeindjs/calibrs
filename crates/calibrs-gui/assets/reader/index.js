// Glue between calibrs and foliate-js: opens `book.epub` (served by calibrs from the
// file on disk), restores the last position and reports every move back over IPC.

import './foliate-js/view.js'
import { EPUB } from './foliate-js/epub.js'
import { configure, ZipReader, BlobReader, TextWriter, BlobWriter } from './foliate-js/vendor/zip.js'

// foliate-js calls these (only at run time, after the imports); WebKit only has
// them natively from Safari 17.4.
Object.groupBy ??= (items, key) => {
    const out = Object.create(null)
    let i = 0
    for (const item of items) (out[key(item, i++)] ??= []).push(item)
    return out
}
Map.groupBy ??= (items, key) => {
    const out = new Map()
    let i = 0
    for (const item of items) {
        const k = key(item, i++)
        if (!out.has(k)) out.set(k, [])
        out.get(k).push(item)
    }
    return out
}

const post = msg => window.ipc.postMessage(JSON.stringify(msg))
const fail = e => {
    console.error(e)
    const el = document.getElementById('message')
    el.textContent = `Cannot open this book: ${e?.message ?? e}`
    el.classList.add('error')
    el.hidden = false
    post({ type: 'error', message: String(e?.message ?? e) })
}

const css = `
    @namespace epub "http://www.idpf.org/2007/ops";
    html {
        color-scheme: dark;
        background: #121212 !important;
        color: #e6e6e6 !important;
    }
    body { background: transparent !important; color: inherit !important; }
    a:link, a:visited { color: #4ac694; }
    p, li, blockquote, dd {
        line-height: 1.5;
        text-align: justify;
        -webkit-hyphens: auto;
        hyphens: auto;
        -webkit-hyphenate-limit-before: 3;
        -webkit-hyphenate-limit-after: 2;
        -webkit-hyphenate-limit-lines: 2;
        hanging-punctuation: allow-end last;
        widows: 2;
    }
    [align="left"] { text-align: left; }
    [align="right"] { text-align: right; }
    [align="center"] { text-align: center; }
    [align="justify"] { text-align: justify; }
    pre { white-space: pre-wrap !important; }
    aside[epub|type~="endnote"],
    aside[epub|type~="footnote"],
    aside[epub|type~="note"],
    aside[epub|type~="rearnote"] { display: none; }
`

// SHA-1 for font deobfuscation. Web Crypto only exists in secure contexts, which a
// custom URL scheme may not be.
const sha1 = async str => {
    const data = new TextEncoder().encode(str)
    if (globalThis.crypto?.subtle)
        return new Uint8Array(await crypto.subtle.digest('SHA-1', data))
    return sha1Fallback(data)
}

const sha1Fallback = bytes => {
    const len = bytes.length
    const words = new Uint32Array((((len + 8) >> 6) + 1) * 16)
    for (let i = 0; i < len; i++) words[i >> 2] |= bytes[i] << (24 - (i % 4) * 8)
    words[len >> 2] |= 0x80 << (24 - (len % 4) * 8)
    words[words.length - 1] = len * 8
    let [a, b, c, d, e] = [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0]
    const w = new Uint32Array(80)
    const rotl = (x, n) => (x << n) | (x >>> (32 - n))
    for (let i = 0; i < words.length; i += 16) {
        for (let t = 0; t < 80; t++)
            w[t] = t < 16 ? words[i + t] : rotl(w[t - 3] ^ w[t - 8] ^ w[t - 14] ^ w[t - 16], 1)
        let [A, B, C, D, E] = [a, b, c, d, e]
        for (let t = 0; t < 80; t++) {
            const [f, k] = t < 20 ? [(B & C) | (~B & D), 0x5a827999]
                : t < 40 ? [B ^ C ^ D, 0x6ed9eba1]
                : t < 60 ? [(B & C) | (B & D) | (C & D), 0x8f1bbcdc]
                : [B ^ C ^ D, 0xca62c1d6]
            const tmp = (rotl(A, 5) + f + E + k + w[t]) >>> 0
            ;[E, D, C, B, A] = [D, C, rotl(B, 30) >>> 0, A, tmp]
        }
        a = (a + A) >>> 0; b = (b + B) >>> 0; c = (c + C) >>> 0
        d = (d + D) >>> 0; e = (e + E) >>> 0
    }
    const out = new Uint8Array(20)
    ;[a, b, c, d, e].forEach((h, i) => {
        for (let j = 0; j < 4; j++) out[i * 4 + j] = (h >>> (24 - j * 8)) & 0xff
    })
    return out
}

// Same as foliate's `makeZipLoader` (not exported), so we can pass our own SHA-1.
const openEpub = async blob => {
    configure({ useWebWorkers: false })
    const reader = new ZipReader(new BlobReader(blob))
    const entries = await reader.getEntries()
    const map = new Map(entries.map(entry => [entry.filename, entry]))
    const load = f => (name, ...args) => map.has(name) ? f(map.get(name), ...args) : null
    const loadText = load(entry => entry.getData(new TextWriter()))
    const loadBlob = load((entry, type) => entry.getData(new BlobWriter(type)))
    const getSize = name => map.get(name)?.uncompressedSize ?? 0
    return new EPUB({ loadText, loadBlob, getSize, sha1 }).init()
}

let view

const onKey = e => {
    if (e.defaultPrevented || e.metaKey || e.ctrlKey || e.altKey) return
    switch (e.key) {
        case 'ArrowLeft': case 'h': case 'PageUp': view?.goLeft(); break
        case 'ArrowRight': case 'l': case 'PageDown': case ' ': view?.goRight(); break
        case 'Escape': post({ type: 'close' }); break
        default: return
    }
    e.preventDefault()
}
document.addEventListener('keydown', onKey)

// Called by calibrs (`evaluate_script`).
window.calibrs = {
    next: () => view?.goRight(),
    prev: () => view?.goLeft(),
    goToFraction: f => view?.goToFraction(f),
}

const main = async () => {
    const res = await fetch('book.epub')
    if (!res.ok) throw new Error(`${res.status} ${res.statusText}`)
    const book = await openEpub(await res.blob())

    view = document.createElement('foliate-view')
    document.body.append(view)
    view.addEventListener('load', ({ detail: { doc } }) =>
        doc.addEventListener('keydown', onKey))
    // Positions seen while opening (the cover, before `init` jumps to the saved one)
    // would overwrite the saved position: only report once restored. Each move also
    // fires several identical events.
    let restored = false
    let last
    const report = detail => {
        if (!restored || !detail?.cfi || !Number.isFinite(detail.fraction)) return
        if (detail.cfi === last) return
        last = detail.cfi
        post({
            type: 'relocate',
            cfi: detail.cfi,
            fraction: detail.fraction,
            chapter: detail.tocItem?.label?.trim() || null,
        })
    }
    view.addEventListener('relocate', ({ detail }) => report(detail))
    view.addEventListener('external-link', e => {
        e.preventDefault()
        post({ type: 'link', href: e.detail.href_ })
    })
    await view.open(book)
    view.renderer.setAttribute('flow', 'paginated')
    view.renderer.setAttribute('max-column-count', '2')
    view.renderer.setStyles?.(css)
    document.getElementById('message').hidden = true
    // A chapter imported from an e-reader may not be found: resume at the share read.
    const { lastLocation, lastFraction } = window.CALIBRS ?? {}
    const resume = lastLocation && view.resolveNavigation(lastLocation) ? lastLocation
        : Number.isFinite(lastFraction) && lastFraction > 0 ? { fraction: lastFraction }
        : null
    await view.init({ lastLocation: resume, showTextStart: true })
    restored = true
    post({ type: 'ready' })
    report(view.lastLocation)
}

main().catch(fail)
