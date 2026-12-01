# Rev diff component

Adapted from the diff module in `gpui-component` 0.8.0, published from
upstream commit `1676826d9d49b90f4d7b6808b69924f58796f6f1` in
https://github.com/longbridge/gpui-kit (`crates/component/src/diff`).
The upstream Apache-2.0 license is included in LICENSE-APACHE.

Rev owns this module and its tests, and it builds on plain GPUI and the app's
`ui` and `syntax` modules: palette, icons, buttons, scrollbars, test queries and
syntax colours come from there, and the module owns its text selection. The
extracted language-name helper (now in `app/syntax/language.rs`) and diff-only
translations retain their upstream behavior. Diff actions use the RevDiff
context.

Run `cargo test --locked --bin rev diff::` to check parser, source coordinates,
selection, copying, folds, highlighting, and scrolling behavior.
