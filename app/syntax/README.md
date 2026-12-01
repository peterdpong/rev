# Syntax highlighting

Tree-sitter grammars and highlight queries shared by the diff and the PR
description's code blocks.

The `queries/*/highlights.scm` files are copied unchanged from `gpui-component`
0.12.0 (`crates/component/src/highlighter/languages`, upstream commit
`7fa360ad951364126c9d76b4842e2765b054c19f` in
https://github.com/longbridge/gpui-kit), which tuned them to the capture names
the colours in `mod.rs` style. They are under the Apache-2.0 licence in
`queries/LICENSE-APACHE`. Python and TSX use the queries their grammar crates
ship, as `gpui-component` did.

`language.rs` maps file extensions and fence names to these language names. It
came with the diff from `gpui-component` 0.8.0 (see `app/diff/README.md`).
