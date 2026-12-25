# A resource screen in React and TypeScript

This builds the demo's Products record body, `catalog-product-sheet`, from a React component
written in TypeScript. It's an example to copy: backroom runs no build step. It serves the one
ES module this produces like any other extension file, and needs no Node at build or run time.

What you get:

- **`src/react-element.tsx`, the glue.** `reactScreen(tag, 'index' | 'detail', View)` and
  `reactFormElement(tag, View)` define a kit element whose body is a React view: one React root
  per element, inside its shadow root. The element becomes the body after the view's first commit,
  a render that throws declines (backroom shows its standard body for that mount), removing the
  element unmounts its root, and moving it keeps the root. The form glue's default `focusField`
  focuses the control whose `data-field` (else `name`) attribute is the field's name. Copy the file
  as it is.
- **`src/product-sheet.tsx`, the screen.** It's typed by the declarations
  `backroom:extension --types products --panel main` wrote, so `record.values.cost_cent` or
  `action === 'restok'` doesn't compile.
- **One module.** esbuild bundles React and ReactDOM into `product-sheet.js` and leaves the kit's
  URL (`/vendor/backroom/kit/v1/kit.js`) as its only import. The build writes no source map and
  fails on any other import, on `eval` and on a dynamic `import()`. The bundle is about 221 KiB
  raw and 69 KiB gzipped; the test fails above 72 KiB gzipped.

## Run it

```sh
cd ui && npm ci && npm run build   # the kit this copies into _kit/ (an app's comes from backroom:extension)
cd ../examples/react-extension
npm ci
npm run kit         # stage _kit/
npm run typecheck   # tsc, including test/types.tsx's expected errors
npm run build       # ../demo-app/extensions/catalog/product-sheet.js and the test fixtures
npm test            # node --test with jsdom and the kit's harness
npm run check       # all of it, and the committed bundle must be what the sources build
```

## Use it in your app

1. Register the module as a lazy entry, so only the page that needs it downloads it, and declare
   the screen on its resource:

   ```rust
   .extension(
       Extension::new("catalog", laravel::embed!("extensions/catalog"))
           .abi(1)
           .lazy_module("product-sheet.js", ["catalog-product-sheet"]),
   )
   // In the resource's `options`:
   o.screens(|s| {
       s.detail("catalog-product-sheet").label("Sheet");
   });
   ```

2. In your app, run `backroom:extension`, which keeps the kit, its declarations and its test
   harness in `extensions/_kit/`, then `backroom:extension --types <resource> --panel <id>`, which
   writes the declared screen's types to `extensions/_types/<id>/<resource>.d.ts`.
3. Copy this directory into your app beside `extensions/`, without `node_modules/`, `_kit/` and
   `.test-build/`. In its `package.json`, set `backroom.kit` to `../extensions/_kit` (`npm run kit`
   stages `_kit/` from there, for the type-check and the tests) and `backroom.out` to
   `../extensions/catalog` (the extension directory the bundle goes in). In `tsconfig.json`, point
   `#types/*` at `../extensions/_types/<id>/*`.
4. Build it and check it: `npm ci`, `npm run build`, then `npm run check`. Rerun `npm run check`
   after `backroom:extension` updates the kit or the types.
5. Commit the built module (mark it `-text linguist-generated` in `.gitattributes`), so your app
   builds without Node.

## Rules the glue keeps, and your views should too

- **Readiness.** `ready: 'manual'` makes the kit hold an early `ready()` until the element's
  stylesheets apply, and `Ready` calls it from an effect after React's first commit, never during
  a render. React commits on its own schedule: in tests, poll for `readied` rather than counting
  ticks.
- **Errors.** A throw in any render reaches `Declines`, which calls `decline(reason)`. React
  catches no asynchronous error (a rejected fetch in your own code): show it in the view, or call
  `decline` yourself.
- **Moves.** A move resolves a `MoveResult` and never rejects. Show its outcome. Don't call
  `refresh()` after `done`: backroom reads the record again after a completed write.
- **Your own React.** The module bundles its own React. It never reads the panel's React (which
  isn't exported), `window.React` or any module of the panel.
- **Styles.** Pass CSS through the kit's `styles`. Don't add `<style>` or `<link>` elements, or
  `style` attribute strings, which a strict CSP refuses. Key theme colours off the
  `data-theme={context.theme}` attribute on your view's root, so a theme change restyles without
  a remount.
- **Compression.** Backroom serves extension files as they are. Compress them in your reverse
  proxy or a compression layer.
