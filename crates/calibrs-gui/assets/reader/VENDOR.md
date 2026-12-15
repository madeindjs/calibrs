# Vendored foliate-js

`foliate-js/` is a subset of [foliate-js](https://github.com/johnfactotum/foliate-js)
(MIT, see `foliate-js/LICENSE`; `vendor/zip.js` is zip.js, BSD-3-Clause), taken at commit
`78914aef4466eb960965702401634c2cb348e9b1`.

Only the files needed to open and paginate EPUBs are kept:

```
view.js epubcfi.js progress.js overlayer.js text-walker.js
epub.js paginator.js fixed-layout.js vendor/zip.js
```

The other modules (PDF, MOBI, FB2, CBZ, TTS, search…) are only reached through dynamic
`import()` on code paths calibrs never takes.

foliate-js has no releases and its API is not stable. To update, download the same files
at a newer commit, update the hash above, and check `index.js` still works: it uses
`<foliate-view>`, `open()`, `init({ lastLocation })`, `goLeft()/goRight()`,
`goToFraction()`, `renderer.setStyles()` and the `load` / `relocate` events.
