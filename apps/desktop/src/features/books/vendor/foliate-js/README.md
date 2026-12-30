# foliate-js, vendored

The books reader's layout engine (DESIGN D-20): https://github.com/johnfactotum/foliate-js
at commit `78914aef4466eb960965702401634c2cb348e9b1` (2026-05-01), MIT (see `LICENSE`).

Only the files the reader uses are here, unchanged apart from these patches, each marked
`Files:` in the code:

- `paginator.js`, `fixed-layout.js`: a section's frame is sandboxed with
  `allow-same-origin` and no `allow-scripts`, so nothing a book holds can run.
- `paginator.js`: a section still loading isn't laid out on a resize or a changed
  setting (it threw); its load lays it out.
- `view.js`: `makeBook` no longer imports zip.js, foliate's pdf.js or fflate. Files reads
  zips in Rust (`files-content`) and always hands `View.open()` a book it built
  (`../../open-book.ts`), so those aren't vendored.

The `.d.ts` files beside them are Files' own: types for the parts Files calls.

To update: download the new commit's archive into an empty folder, copy these files over,
apply the patches again and run the books tests.
