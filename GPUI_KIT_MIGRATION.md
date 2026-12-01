# Moving off gpui_kit onto Zed's gpui

Goal: the app depends on Zed's `gpui` directly and on nothing from gpui_kit (`gpui-pre`,
`gpui-base`, `gpui-component`, `gpui-kit-assets`). This file records the branches, the decisions
made along the way and what's left. Each branch builds on the previous one and passes
`cargo test --bin rev`.

## Status

Done on `gpui-direct-switch`: the app depends on `gpui` and `gpui_platform` from Zed at
`a36d4850f3c0` (2026-11-29) and on nothing from gpui_kit. 125 tests pass, and the binary
launches and runs without panicking. Normal dependencies went from **401 to 326 packages
(−75, −19%)**. Nothing has been checked by eye yet: see "Manual checks" at the end.

## Why

gpui_kit is pre-1.0 (0.8 → 0.12 broke things) and pins its own snapshot of gpui
(`gpui-pre = "=0.3.15"`, Zed at `a36d485`). Every gpui fix reaches us only when the kit cuts a
new snapshot, bundled with its own breaking changes. The app uses a small part of it: one
filter field, two form fields, a couple of popovers, a markdown view and the diff.

Upstream gpui is not stable either (pre-1.0, no semver, git-only for current versions). Going
direct removes one of the two moving layers and lets us choose when to update gpui.

`gpui-base` can't be kept: it is pinned to `gpui-pre` (or the kit's `gpui-fast`), and a Cargo
`[patch]` can't substitute a differently named crate. So everything goes.

## Branches

| # | Branch | Stage | Tests |
|---|---|---|---|
| 1 | `chore-app-layout` (draft PR #40) | Move `native/` to `app/`, flatten `native/app/`, group `ui/` and `branches/` | 106 |
| 2 | `ui-kit-adapters` (draft PR #41) | Feature modules reach the kit only through `app/ui/` | 106 |
| 3 | `deps-gpui-kit-0.12` (draft PR #42) | gpui-kit 0.8.1 → 0.12.0, whose gpui is the Zed commit we'll pin | 106 |
| 4 | `gpui-direct-icons` | App-owned icons, title bar and window options | 107 |
| 5 | `gpui-direct-syntax` | App-owned tree-sitter grammars, queries and syntax colours | 109 |
| 6 | `gpui-direct-overlays` | App-owned button, motion, popover, popup, focus trap and tooltip | 113 |
| 7 | `gpui-direct-markdown` | PR description markdown on `pulldown-cmark` and gpui text | 118 |
| 8 | `gpui-direct-text-field` | App-owned single-line text field from gpui's input example | 121 |
| 9 | `gpui-direct-diff` | The diff off the kit: test queries, palette, scrollbars, text selection | 124 |
| 10 | `gpui-direct-switch` | Depend on Zed's gpui; drop gpui-kit | 125 |

## Decisions

### D1. Depend on Zed's gpui, pinned by git to `a36d485`.

`gpui-pre` 0.3.15 is a snapshot of exactly that commit (`a36d4850f3c087bfef8a3552e2e15d72d97efdf4`
on Zed main; GitHub's API doesn't resolve the 7-character form, which made it look missing), so
the switch changed no gpui APIs: it compiled first time. Later updates are deliberate pin bumps.
`gpui_platform` gets the features the kit enabled (`font-kit`, `wayland`, `x11`,
`runtime_shaders`). The first fetch of Zed's repository took about 100 s. crates.io `gpui` 0.2.2 is too old: it lacks
`app_owns_titlebar_drag` and `aria_label`, which the app uses.

*Ruled out:* keeping `gpui-base` (pinned to `gpui-pre`, see "Why") and staying on gpui_kit with
only gpui-component removed (the earlier plan; measured saving was about 26 packages).

### D2. Keep the three existing PRs (#40–#42).

The file moves and the `ui/` seam are needed either way. The 0.12 upgrade matters because its
gpui snapshot is the Zed commit we pin, so the switch at the end is API-neutral. The earlier
branches without PRs (`ui-own-icons`, `ui-base-overlays-markdown`, `ui-base-input`,
`docs-gpui-kit-migration`) were deleted: they moved code onto gpui-base, which is now also going.
Their icons and title bar commit was carried over unchanged as `gpui-direct-icons`.

### D3. Own the icons and the title bar (`gpui-direct-icons`).

29 Lucide SVGs embedded with `include_bytes!` (ISC licence kept beside them) and a small `Icon`
element. The title bar ports the kit's macOS behaviour: drag to move, double-click to zoom,
presses on controls don't move the window. Linux now asks for server-side decorations instead of
the kit's hand-drawn buttons. The title bar still calls two gpui-base selection helpers; they go
with the diff's selection (step 5 below).

### D4. Own syntax highlighting (`app/syntax/`).

The grammar crates are now direct dependencies (rust, javascript, typescript/tsx, python, json,
markdown; the same six the kit features enabled, plus json which it always had). The kit's tuned
`highlights.scm` files are copied unchanged under Apache-2.0 with provenance in
`app/syntax/README.md`, so captures are identical. Colours are the kit's default dark syntax
theme, written out in `syntax::style`, with the same `keyword.control` → `keyword` fallback.

*Kept as before:* no language injections; each diff hunk is parsed on its own.

*Still on the kit:* the PR description's code blocks are highlighted by the kit's `TextView`
until the markdown step replaces it, so the kit's `tree-sitter-*` features stay on until then.

### D5. Text fields start from gpui's `examples/input.rs`, not a copy of gpui-base's input.

You chose this. gpui's example already implements `EntityInputHandler`, which is what IME needs.
We build a single-line field with only what the app uses. Done in branch 8, see D8.

### D6. Own the button, motion, popover, popup, focus trap and tooltip (`gpui-direct-overlays`).

All in `app/ui/`, on plain gpui:

- `button.rs`: a focusable `div` with `Role::Button`, selected/disabled style refinements, and
  the accessibility node marked disabled. gpui already turns Return/Space on a focused element
  into a click. Same API as gpui-base's `Button`, so callers didn't change.
- `motion.rs`: `f32` transitions kept in keyed state, which is all the app animates (folder
  icon, sidebar slide, pill width, popover fade). Reversing mid-way takes as long as it had run,
  as before. Respects the system's reduce-motion setting by jumping to the end.
- `popover.rs`: `Popup` draws content with `deferred(anchored())` at the trigger's bounds from
  the previous frame, kept 8 px inside the window. `Popover` adds click/Return/Space to toggle,
  focus into the content, Escape and click-outside to close, and focus back to where it was.
  The focus trap cycles gpui's tab order until focus lands back inside; an element opts in by
  adding `FocusTrap` to its key context (the branch popover's is now `"RevPopover FocusTrap"`).
- `tooltip.rs`: one tooltip at a time, drawn by a `TooltipLayer` in the root view, centred under
  the trigger, with the kit's 500 ms delay and 300 ms grace period. gpui's built-in `.tooltip()`
  wasn't used because it follows the mouse, and tooltips under their trigger is what #30 asked
  for.

*Not ported (unused by the app):* nested popovers, RTL anchors, `DismissEvent` from content,
hover-card behaviour beyond what `PrDescription` already does itself.

*Tests:* the kit's `find_by_label` relied on its element observation. Buttons now add an
invisible, label-tagged child in test builds only (`ui::test::label_bounds`). New tests cover
button clicks while disabled, transitions, popover open/Escape/click-outside, and Tab wrapping
in a focus trap.

### D7. Render PR-description markdown ourselves (`gpui-direct-markdown`).

`ui/markdown.rs` parses with `pulldown-cmark` (no default features) into a small block tree and
draws it with gpui's `StyledText`/`InteractiveText`: headings, paragraphs with bold, italic,
strikethrough and inline code, links (click opens the browser), bullet, numbered and task lists,
block quotes, fenced code highlighted by `app/syntax`, tables with alignment, and rules.

*Choices:* HTML isn't rendered. Comments (PR templates are full of them) are dropped, `<br>`
breaks the line, other tags are removed and their text kept. Images show their alt text as a
link. Colours and sizes are app palette values (code and inline-code background `HOVER`, table
header `SUBPANEL`, quote bar `CONTROL_BORDER`).

*Lost:* the PR description text can no longer be selected and copied. gpui has no selectable
text element; the kit's came from its window-wide `TextSelection`. If this matters, it can come
back with the diff's own selection (step 2 below).

The kit's `tree-sitter-*` features are now off; the grammars are only the app's direct
dependencies. The language-name helper moved from `diff/` to `syntax/`, since markdown fences
use it too.

### D8. The text field (`gpui-direct-text-field`).

`ui/input.rs` (about 1,000 lines with tests) keeps the API callers used: `text_field_state`,
`text_field(..).id().prefix().cleanable().focus_bordered().disabled().aria_label()`, `value()`
and `set_value()`, and observers are notified on every edit. On top of the gpui example:

- Keys (macOS conventions): Option/Cmd movement and selection, Option-Backspace and
  Cmd-Backspace, Ctrl-A/E/B/F/D/W, Up/Down to the ends, Cmd-Z / Cmd-Shift-Z, Cmd-X/C/V, and
  Ctrl-Cmd-Space for the character palette.
- Undo: one step per discrete edit; consecutive typing joins one step, and an IME composition
  is one step.
- Mouse: click to place, drag or Shift-click to select, double-click selects a word,
  triple-click selects all.
- Long text scrolls horizontally to keep the cursor in view, and IME candidate windows follow
  the scroll.
- Pasted newlines become spaces. Disabled fields ignore input, leave the tab order and dim.
- Accessibility: `Role::TextInput` with the label, value and placeholder.
- The key context is now `TextField` (was the kit's `Input`), so the popover's Escape and
  Cmd-Enter bindings in `rev.rs` use `RevPopover > TextField`.

*Dropped:* the right-click Cut/Copy/Paste menu (the kit drew a native NSMenu; gpui has no
context menu, and the keyboard shortcuts cover it), caret blinking (the caret is solid), and
the kit's soft focus ring (the border still takes the focus colour). `SELECTION` is now a theme
constant.

### D9. The diff (`gpui-direct-diff`, four commits).

1. *Test queries.* The diff's tests found elements through the kit's observation layer.
   `ui/observe.rs` wraps an element (`.test_support()`) and, in test builds only, records its
   id path and bounds in the element's state, so records vanish with the element.
   `ui::test::TestWindowExt` gives the same `find`, `find_all`, `within`, `click`, `drag`.
2. *Palette, icons, buttons.* Colours come from `ui::theme` constants with the values
   `theme::init` gave the kit (radius 6, mono size 13), four Lucide arrows were added, and fold
   and conflict commands use a compact ghost `BaseButton`. `ui::theme::mono_font_family` now
   probes for Menlo/Monaco/Courier New itself (once per process).
3. *Scrollbars.* `ui/scrollbar.rs` (about 300 lines, versus the kit's 6,400 for scrollbar,
   mask and bounce) draws a thin overlay thumb for `ListState`/`ScrollHandle` that shows while
   scrolling or hovered and fades after 1.2 s, with thumb drag and track click. Sideways
   trackpad motion is applied by a scroll handler on the diff body. **Dropped:** the elastic
   bounce at the ends; scrolling stops at the edge.
4. *Text selection.* The diff owns it: a press on code text (right of gutters) starts it,
   dragging extends it with auto-scroll past the edges, double/triple-click select a
   word/line, Shift extends, and ends snap to the nearest character boundary. Anchor and cursor
   are the same encoded source keys as before, so copying is unchanged. `ui::selection` keeps a
   per-window registry so other views still clear it. **Not ported:** touch selection handles,
   and selecting across separate views (only the diff is selectable now that the PR
   description isn't).

*Caveat:* `origin/feat-diff-renderer-prototype` rewrites `native/diff` from an older base
(Nov 11). These commits touch `app/diff/{mod,state,selection}.rs`, so merging the prototype
later will conflict; the conflicts are mechanical (kit types swapped for app ones).

### D10. The switch (`gpui-direct-switch`).

`Cargo.toml` depends on Zed's `gpui`/`gpui_platform` (and `gpui` with `test-support` for
tests); the `extern crate gpui_kit as gpui` alias is gone. What the kit did at startup and how
it's replaced:

- `gpui_kit::application()` → `gpui_platform::application()` with the app's icon assets.
- `gpui_kit::open_window` wrapped the view in the kit's `Root` → windows open the view directly.
  `Root` moved focus on Tab/Shift-Tab; the app's root view now does
  (`ui::popover::TabNavigation`), with focus traps still taking precedence.
- `gpui_kit::init` and `theme::init` set up the kit's theme, inputs and overlays, which nothing
  uses now, so both are gone. The kit's icon bundle fallback is gone too.

*Not measured:* clean build time before and after.

## What's left

Nothing in the migration. Follow-ups worth considering:

- The manual checks below, especially IME and the diff's selection and scrollbars.
- Merging `origin/feat-diff-renderer-prototype`, if it's still wanted, will conflict with D9.
- Bumping the gpui pin is now a one-line change; expect API breakage to fix each time.

## Manual checks

Beyond the per-branch items below: after branch 10, Tab and Shift-Tab move focus through the
window, and the window opens with the right size, title bar and traffic lights.


`cargo test` doesn't render pixels or exercise the platform, so check these in the real window:

- [ ] Icons: header pills, sidebar, file tree status icons, folder open/close (branch 4)
- [ ] Title bar: drag, double-click zoom, controls in the bar click on first press, full-screen
      inset (branch 4)
- [ ] Diff syntax colours look the same as before in Rust, TS/TSX, JS, Python, JSON and Markdown
      files (branch 5)
- [ ] Tooltips: delay, look, placement under the trigger, instant when moving between buttons,
      hidden on click and scroll (branch 6)
- [ ] Commit picker and branch popover: open/close by click, Return/Space on the trigger,
      Escape, click outside, focus returns to the trigger, Tab stays inside the branch popover,
      fade in/out (branch 6)
- [ ] PR description hover card still opens and fades (branch 6)
- [ ] File filter and branch/PR fields: typing, selection by mouse and keys, undo, paste, clear
      button, focus border, disabled while submitting, Escape and Cmd-Enter in the popover, long
      text scrolls (branch 8)
- [ ] Japanese/Chinese IME in both fields: marked text underline, candidate window position,
      Return to commit composition doesn't submit (branch 8)
- [ ] Diff: drag-select across lines and copy, double/triple-click, Shift-click, auto-scroll
      when dragging past the top/bottom, line-number drags still select lines (branch 9)
- [ ] Diff scrollbars: appear on scroll, fade, drag the thumb, click the track; sideways
      trackpad scroll in unwrapped mode (branch 9)
- [ ] Diff fold/conflict buttons and colours look as before (branch 9)
- [ ] PR description: headings, lists, task lists, links open the browser, inline code, fenced
      code colours, tables, quotes; a real PR template with HTML comments (branch 7)
- [ ] Buttons: hover, pressed, disabled look; VoiceOver reads labels and disabled state (branch 6)
