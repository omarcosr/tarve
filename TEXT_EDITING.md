# Text editing inventory

Status of `Input`/`TextArea` editing in `native/src/tree.rs` before any move to Parley's `PlainEditor` (plan item 4b). The inventory was taken with Parley `=0.11.1`; Tarve now pins `=0.13.0` (`native/Cargo.toml`).

## Size

~2,000 lines in 47 methods of `Tree` (at the time of the inventory), plus word/grapheme helpers and the text layout in `native/src/text.rs`. The single largest piece is `Tree::key` (~390 lines), which also routes keys for buttons, sliders, splitters, radio/tab groups and roving focus — only its second half is text editing.

## Behaviours

| Behaviour | Where | Covered by tests | `PlainEditor` 0.11 |
|---|---|---|---|
| Caret left/right by grapheme | `key` → `previous_boundary`/`next_boundary` | `input_deletes_unicode_graphemes_…` | yes (`move_left/right`, visual) |
| Word left/right, select by word | `key` → `*_word_boundary` | `word_boundaries_…`, `word_keys_move_select_and_delete_by_word` | yes (`move_word_*`, `select_word_*`) |
| Home/End (input: text edges; textarea: visual line) | `key`, `textarea_visual_edge` | `shift_home_and_end_select_to_the_edges` | yes |
| Up/Down in textarea (visual column) | `textarea_vertical_index` | `textarea_edits_multiple_lines_…` (1 case) | yes (`move_up/down`) |
| Page Up/Down in textarea: caret a page at its column, text scrolls a page | `textarea_page` | `page_down_and_up_move_a_text_areas_caret_a_page_and_scroll_it` | no |
| Ctrl/Cmd+Home/End in textarea: start/end of the text | `key` (`ModHome`/`ModEnd`) | `ctrl_home_and_end_go_to_the_start_and_end_of_a_text_area` | yes (`move_to_text_start/end`) |
| Shift+movement extends selection | `key` (`selecting`) | `ShiftArrow*`, `ShiftWord*` | yes |
| Select all | `key` | yes | yes |
| Backspace/Delete, by grapheme and by word | `key` | Backspace, word variants, `delete_removes_the_grapheme_after_the_caret_or_the_selection` | yes |
| Typing/paste replaces the selection | `insert_text` (`type_text` sends text typed outside a field to the collection's type-ahead) | indirect (IME, OTP) | yes (`insert_or_replace_selection`) |
| Enter: newline (textarea), submit (input, `submitOnEnter`, `Mod+Enter`) | `key` | `input_and_textarea_emit_explicit_submit_events` | no — app policy |
| Undo/redo with typing coalescing, pauses, delete/paste groups | `undo_edit`, `commit_edit` | 5 `native_undo_*` tests | **no undo** |
| Controlled value: reject/revert, reset history on external change | `commit_edit`, `revert_rejected_edit`, `set_input` | `rejected_controlled_edit_…`, `native_undo_history_resets_…` | no — app policy |
| Password masking (render and copy) | render + `selected_text` | `password_input_masks_…` | no |
| Number validation on commit | `commit_edit` | `number_input_rejects_…`, IME variant | no |
| IME preedit, commit, cancel, candidate area | `ime_*` (~250 lines) | 7 `ime_*` tests | yes (`set_compose`, `ime_cursor_area`) |
| Pointer: place caret, drag select | `place_text_caret_from_pointer` | `pointer_drag_selects_partial_input_text` | yes (`move_to_point`, `extend_selection_to_point`) |
| Pointer: double click selects a word, triple click a paragraph; dragging on extends by them | `select_field_unit`, `extend_field_unit` (`tree/multi_click.rs`) | `tests/pointer_input.rs` | partly (`select_word_at_point`, `select_hard_line_at_point`; no extension by unit) |
| `userSelect` none/text/all | `user_select_mode` | 5 `user_select_*` tests | no — app policy |
| Textarea scrolling to keep the caret visible | `ensure_focused_textarea_caret_visible` | textarea tests | no |
| Selection drag past a scroll area's edge (out of the window too) auto-scrolls it, the selection following | `advance_auto_scroll` (`tree/system_drag.rs`) | `a_text_selection_dragged_past_its_text_area_scrolls_it_and_selects_on`, `a_selection_dragged_past_the_windows_top_left_corner_scrolls_up` | no |
| Caret blink that goes idle | `caret_*`, `touch_caret` | `caret_blinks_…` | no |
| OTP slots | `select_otp_slot_from_pointer` | 4 OTP tests | no |
| Accessibility text selection | `accessibility_*` | a11y smoke (Windows) | yes (`select_from_accesskit`, `accessibility`) |
| Edit menu (secondary click, Menu key, Shift+F10): Undo, Redo, Cut, Copy, Paste, Delete, Select All enabled by state, each running its shortcut's code; `onContextMenu` `preventDefault()` keeps it shut | `tree/edit_menu.rs` (`edit_action`, `clipboard_edit`, drawn menu), `runtime/edit_menu.rs` (Windows popup menu) | `tests/edit_menu.rs`, `packages/test` render test, Go `TestContextMenuEvents…` | no |
| Touch selection: a long press selects a word (haptic on Android), a tap places the caret; start/end or caret handles drag the selection (auto-scrolling the field past its edge); a floating toolbar runs the edit menu's Cut, Copy, Paste, Select All; hidden while dragging or scrolling, gone on blur, typing or a mouse | `tree/touch_select.rs`, `touch.rs` (`long_press_due`), `runtime/touch_input.rs` | `tests/touch_select.rs`, `packages/test` render test, `scripts/renderer-parity.tsx` | no |
| Parked editors in virtual lists keep value/caret | virtual list | `…parked_editor_retains_…` | no |

## What this means for the migration

- `PlainEditor` would replace the **cursor model** (movement, selection, deletion, IME composition, hit testing): roughly the `key` text branch, `ime_*`, `place_text_caret_from_pointer` and the `textarea_*` geometry — an estimated 700–900 lines.
- Undo/redo, controlled values, masking, number validation, `userSelect`, submit, OTP, caret blink and textarea scrolling stay in Tarve (~1,100 lines) and would have to be layered on top.
- `PlainEditor` owns its own text and `Layout`. Tarve already lays out every text node in `TextEngine`; each focused field would then have a second layout that must be kept in sync with the node value, styles and width, and painted from the editor's layout instead of `TextEngine`'s.

## Parity tests added before a spike

Added in `native/src/tests.rs` so a `PlainEditor` adapter has to match today's behaviour:

1. `delete_removes_the_grapheme_after_the_caret_or_the_selection` — plain `Delete`, and `Backspace`/`Delete` at the edges are no-ops.
2. `shift_home_and_end_select_to_the_edges` — input and textarea (visual line).
3. `textarea_up_and_down_keep_the_column_and_stop_at_the_edges` — goal column across a shorter line, first/last line.
4. `typing_and_pasting_replace_the_selection`.
5. `caret_is_clamped_when_the_value_shrinks_under_it`.

Writing them found two behaviour gaps, fixed with them:

- `Backspace` at the start and `Delete` at the end emitted a `change` event with the unchanged value; they are now no-ops.
- Textarea Up/Down had no goal column: passing a shorter line pulled the caret left for the rest of the run. The column from where the run started is now kept (`Tree::vertical_goal`).

## Decision (2026-09-30): keep the native editor

The `PlainEditor` spike was not started. Tarve keeps its own editing code because:

- `PlainEditor` would replace only the cursor model (~700–900 lines); undo/redo, controlled values, masking, number validation, `userSelect`, submit, OTP, caret blink and textarea scrolling (~1,100 lines) stay either way.
- `PlainEditor` owns its text and `Layout`. Every focused field would carry a second layout kept in sync with the node's value, styles and width, painted instead of `TextEngine`'s — new sync code in exchange for the removed lines.
- The existing editor is now covered by the parity tests above, which also fixed its two known gaps.

Revisit when Parley's editor gains undo and can render from an external layout, or when bidirectional/vertical text requires visual cursor movement that `TextEngine` does not model.

## The app's editing API (protocol additions, not yet versioned)

What browsers give script on an `<input>`/`<textarea>`, built on the editor above (`native/src/tree/text_api.rs`):

| API | DOM equivalent | Behaviour |
|---|---|---|
| `app.textField(id).selectionStart/End/Direction`, `.selection()` | `selectionStart`, `selectionEnd`, `selectionDirection` | Read synchronously (`selection` request with `id`); UTF-16 offsets. `null` unless the field has focus: Tarve keeps one caret and selection, the focused field's (`Tree::caret`). |
| `.setSelectionRange(start, end, direction?)`, `.select()` | `setSelectionRange`, `select()` | `setSelection` command. Clamped to the value, a start past the end starts there, offsets inside a surrogate pair name its character. The field takes focus first (the DOM keeps a selection per field instead). |
| `.setRangeText(text, start?, end?, selectMode?)`, `.insertText(text)` | `setRangeText`, `execCommand("insertText")` | `replaceText` command. Without a range it replaces the selection (a field without focus: its end). Typed as a paste is: `\r\n`/`\r` become `\n`, control characters a text area does not keep are dropped, cut to `maxLength`; a read-only, disabled or inert field (or one in a disabled or inert container) or a number field it would make invalid keeps its value. One undo step (`EditKind::Other` through `commit_edit`) and `change`, as typing. `selectMode` follows the DOM's rule, `preserve` by default, and applies to a focused field even when the value stays the same (the same text, an empty insert): then only `selectionChange`, no `change`. |
| `onSelectionChange({ start, end, direction })` | `selectionchange`, `select` | `reportSelection` node flag (set only with the handler) and `selectionChange` event, queued with the interaction events after each input or command when the focused field's anchor or caret moved: one per input, never for a field without the handler. |
| `onPasteText(text)` | `paste` with `preventDefault()` | `reportPaste` node flag (set only with the handler): a paste of text (its shortcut, the edit menu, the touch toolbar, a Linux middle press's PRIMARY selection) into the editable field inserts nothing and drops an open composition, as a paste typed in does; a `paste` event carries the clipboard's text as it is, line breaks and tabs an Input would drop kept, and the app inserts what it wants (`insertText`). Text typed or committed by an IME is no paste. |
| `inputMode`, `enterKeyHint`, `autoCapitalize`, `autoCorrect`, `spellCheck` | the same attributes | Node fields (`NodeExtra::text_hints`, wire ids after `pointerHandlers`). See below. |

The Go host has the same: `App.TextField(id)` with `Selection`, `SetSelectionRange`, `Select`, `SetRangeText`, `ReplaceSelection`, `InsertText`, `onSelectionChange(TextSelection)` and `onPasteText(string)`.

Protocol additions (the version is bumped with the wave): commands `setSelection { id, start, end, direction? }` and `replaceText { id, text, start?, end?, selectMode? }`; `selection` takes an optional `id` and its answer adds `start`, `end`, `direction`; event `selectionChange { id, start, end, direction }`; node fields `inputMode`, `enterKeyHint`, `autoCapitalize`, `autoCorrect`, `spellCheck`, `reportSelection`.

### Soft-keyboard hints by platform

`native/src/keyboard_hints.rs` maps them; a field that sets none keeps the keyboard every field had before, with no call made for it.

| Platform | `inputMode` | `enterKeyHint` | `autoCapitalize`, `autoCorrect`, `spellCheck` |
|---|---|---|---|
| Android | `EditorInfo.inputType`: text, number, number+decimal, phone, email, URI classes (a number field: signed decimal; a password: its variation). `none` hides the keyboard while the field keeps focus. | `imeOptions` action (enter: none, done, go, next, previous, search, send; a text area without one: no Enter action, Enter breaks the line). The action key arrives as Enter: `onKeyDown("Enter")`, `onSubmit` on an Input, as Chrome does. | `TYPE_TEXT_FLAG_CAP_*`, `AUTO_CORRECT`, `NO_SUGGESTIONS` (either off). |
| Windows | Touch keyboard `InputScope` (`SetInputScope`, msctf loaded on first use): digits, number, telephone, email, URL, search. `none`: the default scope. Tarve never opens the touch keyboard itself, but no input scope keeps it closed when Windows opens it for a touch tap on a field. | No equivalent: no-op. | No equivalent: no-op. |
| Linux, macOS | No-op: winit 0.30 only exposes `ImePurpose` Normal/Password/Terminal, so Wayland's text-input content types are out of reach. | No-op. | No-op. Tarve draws no spelling marks on any platform. |

On Android a hinted field types through `TarveActivity.EditorView` (its `EditorInfo` carries the hints): the keyboard's composition is the field's IME preedit, a commit is typed, and `deleteSurroundingText`/`…InCodePoints` delete exactly the UTF-16 units or code points named before and after the selection or composition (`Tree::delete_surrounding`, one undo step; a count ending inside a character takes all of it), not a Backspace per unit. The Enter action comes as a key event (BaseInputConnection's dummy mode). Each connection carries a session (`native/src/editor_session.rs`): its edits apply only to the field it was opened for while it is current. When focus moves to another hinted field, or the tree drops the composition (a press in the field, `setSelectionRange`, `setRangeText`, a new value from the app), the runtime starts a new session and `resetEditor` clears the connection and restarts the keyboard; what the old connection still sends (its composition, committed as it closes) is dropped, never typed into the next field or at the moved caret. A keyboard restart on the same field (its hints change, or `inputMode="none"` closes it) commits the open composition into the field first, as an EditText's `restartInput` does. Fields without hints keep NativeActivity's own keyboard.

On every platform, a composition still open when focus leaves its field (another field, a press elsewhere, `blur()`, the window losing focus, the field disabled or made inert) is committed into that field, as Chrome does on blur: one `onChange`, sent before the `onBlur` and the next node's `onFocus` (`Tree::ime_finish`, `blur_events`). A field removed mid-composition takes nothing. What the IME or the old connection still sends for that composition is ignored, so it is never typed twice.

### PRIMARY selection (Linux)

Selecting text in a field or in selectable text sets PRIMARY once the selection is made (after the drag, or the key), and a middle press in an editable field moves the caret under the pointer and pastes PRIMARY there (a `reportPaste` field gets it as a `paste` event instead, as a clipboard paste). A worker thread (`runtime/primary_selection.rs`, started by the first selection or middle press) holds arboard's X11 connection, which serves the selection while it lives; the event loop only hands it the latest text, and offers waiting together are set once. Password fields never set it. It works on X11 and on Wayland through XWayland (compositors bridge X11's PRIMARY to the Wayland primary selection). Missing: a Wayland session without XWayland has no PRIMARY, as the native `zwp_primary_selection` protocol is not wired (arboard's `wayland-data-control` covers only wlroots/KDE's data-control). Windows and macOS have no PRIMARY: unchanged.

## Editors the app draws: the text client and text layout APIs

`<textarea>` edits a value Tarve holds. A code editor (highlighting, gutters, several carets, a document of a million lines with only its visible lines laid out) or a rich text editor (styled runs, paragraphs, lists) holds its own document model and draws it itself. Two APIs let a package build one without the core knowing its model; `examples/editor-minimal` is one written only on them.

### Text client (`textClient`)

A `View`, `Row`, `Column` or `Scroll` with `textClient` takes keyboard focus (as `focusTarget`) and is typed into with events instead of editing a value (`native/src/tree/text_client.rs`):

| Prop / event | What it carries |
|---|---|
| `textClient={{ caret, tab, multiline, readOnly, value, valueOffset, documentLength, selection, lines, keys }}` | `caret`: the caret's box in the node (px), where the IME's candidate window goes (`Tree::ime_cursor_area`, then winit's `set_ime_cursor_area`). `tab`: Tab and Shift+Tab are commands (`insertTab`, `insertBacktab`) instead of moving focus; Ctrl+Tab and Ctrl+Shift+Tab still move it, as in a browser's text area, and a `readOnly` client lets Tab move it. `multiline`, `value`, `selection`: what assistive technology reads, a text run per line, as a text area's (`AccessibilityTree::text_client`). For a large document `value` is a window of lines around the caret: `valueOffset` is where it starts in the document and `documentLength` the document's length; `selection` (and the `setSelection` command) are in the document's UTF-16 offsets, mapped to and from the window. AccessKit has no property for a value's place in a larger document, so a screen reader reports positions within the window. `lines`: each of `value`'s lines (split at `\n`) as it shows, `{ layout, x, y }` (the `TextLayout` it is drawn from, placed in the node; `null` for one off screen): assistive technology finds each character there, so a magnifier or Narrator follows the caret; without it a line has no character boxes. `readOnly`: moves, selection and copy only. `keys: "raw"`: its keys reach `onTextKey` as they come instead of commands (below). |
| `onTextInput({ text, range? })` | Typed text and the IME's commit: it replaces the open composition (which ends), else the selection. Control characters other than `\n` and `\t` are dropped. |
| `onComposition({ text, cursor, range? })` | The IME's composition (preedit), `cursor` its caret or selection in it (UTF-16); `text: ""` when it ends (cancelled, or committed by the `onTextInput` that follows). While it is open, keys are the IME's. |
| `onTextCommand({ command, extend, text?, selection? })` | `TextCommand`: the moves (`moveLeft` … `moveDocumentEnd`, `movePageUp/Down`, by character, word, line, page, document), the deletes (`deleteBackward/Forward`, by word, `deleteToLineStart/End`), `insertParagraph`, `insertLineBreak` (Shift+Enter), `insertTab`, `insertBacktab`, `submit` (Ctrl/Cmd+Enter), `selectAll`, `undo`, `redo`, `copy`, `cut`, `paste` (with the clipboard's `text`, line breaks as `\n`), `setSelection` (assistive technology moved the selection: `selection` in the document's UTF-16 offsets). `extend`: Shift held. |

`range` (`{ start, end }`, the document's UTF-16 offsets) is what the text or composition replaces when the platform says so; desktop platforms never send it (the open composition, else the selection, is replaced), a mobile keyboard will. An app applies it when present.

Keys map with the platform's bindings, the same for a text area (`runtime::key_name`):

| | Windows, Linux | macOS |
|---|---|---|
| Word left/right, delete a word | Ctrl+Left/Right, Ctrl+Backspace/Delete | Option+Left/Right, Option+Backspace/Delete |
| Line start/end | Home/End | Cmd+Left/Right, Home/End, Ctrl+A/Ctrl+E |
| Document start/end | Ctrl+Home/End | Cmd+Up/Down, Cmd+Home/End |
| Delete to line start/end | — | Cmd+Backspace/Delete |
| Undo, redo, select all | Ctrl+Z, Ctrl+Shift+Z or Ctrl+Y, Ctrl+A | Cmd+Z, Cmd+Shift+Z, Cmd+A |
| Copy, cut, paste | Ctrl+C/X/V, Ctrl+Insert (copy), Shift+Insert (paste) | Cmd+C/X/V (the edit menu) |

The keys a client has no command for are still its own: nothing scrolls by them. Copy, Cut and Paste come from the shortcuts and the edit menu's actions as commands: the app writes the clipboard itself (`clipboard.writeText`); a paste of something other than text (files, an image) reaches `onPaste` as before. On Linux an editable client's selection becomes PRIMARY and a middle press on it pastes PRIMARY as `onTextInput` at its caret, after the press moved it.

A composition open when focus leaves the client (or a press inside it, before its `onPointerDown` moves the caret, or the client turning `readOnly`) is committed where it shows, as fields and browsers do: `onComposition({ text: "" })`, then `onTextInput` with its text, before `onBlur`. The app ends it itself with `app.commitComposition()` (the same commit) or `app.cancelComposition()` (`onComposition({ text: "" })` only); either way the platform's IME lets go of it and what it still sends of it is not typed again (Go: `app.CommitComposition()`, `app.CancelComposition()`).

#### Raw keys (`keys: "raw"`)

A client that interprets keys itself (a terminal) sets `textClient={{ keys: "raw" }}`: while it has focus, each key going down and up reaches `onTextKey({ phase, key, code, text?, repeat, ctrlKey, altKey, shiftKey, metaKey })`, named as the app's `keyboard` events name it (DOM `key` and `code`), instead of becoming a command (`runtime::raw_key_down`, `raw_key_up`). `text` is what a key going down types (none with Ctrl or Meta held, none for Enter, Tab, Backspace, Escape and other keys that type a control character); typing reaches the client only there, not as `onTextInput`. A release reaches every raw client its press or a repeat of it reached, also one that focus has left since, so that none takes the key as still down; it reaches none whose press a hotkey or Ctrl+Tab took.

Core maps none of its keys then: Ctrl+C/X/V, Ctrl+Insert and Shift+Insert, select all, undo, redo, Ctrl+Enter (`submit`), Tab and Shift+Tab (whatever `tab` says) are keys; Escape closes no modal or overlay; F10 and Alt with a letter open no menu, the drawn menu bar's (their hotkeys are registered `menuKey`: the `shortcut` event says `rawKeys` and they do not run) and Windows' native one (its `SC_KEYMENU` is dropped, `os_window::key_menu_held`; Alt+Space still opens the window menu); F1–F12, Backspace, Home, End, PageUp and PageDown keep every modifier. Core still takes:

- the IME: its composition and commit reach `onComposition` and `onTextInput` as for any client, and while it composes the keys are its;
- an open drawn menu or popup menu, which takes the keys until it closes;
- the edit menu, the context menu and the menu bar's Edit role: Copy, Cut and Paste reach `onTextCommand` (Paste with the clipboard's text);
- Ctrl+Tab and Ctrl+Shift+Tab, the way out: focus moves on;
- the Menu key (the `context` event; Shift+F10 is a key);
- the app's hotkeys (`registerHotkey`) and menu accelerators, which run instead of the key, `zoomShortcuts`, and the system's keys (Alt+F4, Cmd+Q, Android's Back).

In a modal whose only focusable node is a raw client, Ctrl+Tab comes back to the client and Escape is its key, so no key leaves the modal: an app that puts a raw client in a modal gives it another way out, a button in the modal or an app hotkey registered `{ whileModal: true }` (hotkeys run before the client gets the key).

Without `keys`, nothing of it runs: a press checks the focused client once, and a release looks at a list of held keys that stays empty. Go: `tarve.TextClient{Keys: "raw"}` and `"onTextKey": func(tarve.TextKeyEvent)`.

`inspect()` reports `ime`: the target, whether the platform turned the IME on, and the candidate window's area. Scripts drive the IME with the `input` actions `imeEnable`, `imePreedit` (`text`, `cursor` in UTF-8 bytes), `imeCommit`, `imeCancel`, `imeDisable`, which reach the tree's IME handling the platform's IME events reach (`imePreedit`, `imeCommit` and `imeCancel` go to the focused field or client, `Tree::scripted_ime`). A node without `textClient` carries nothing of it (no wire key, no field), and no part of it runs.

### Text layout (`layoutText`)

`layoutText(text, { style, runs, width })` shapes and breaks a paragraph on the calling thread exactly as a `<Text>` with that style and width does (the same `TextEngine`, Parley, with the window's fonts, `native/src/text_layout.rs`, one FFI entry `tarve_text_layout` opened on the first call). Its text goes through the code a `<Text>` compiles with (`layoutStyledText` in `inline-text.ts`, `inline.go`): `whiteSpace` collapses spaces and breaks as it does (`normal`, `nowrap`, `pre-line`; `pre` keeps them), and `textTransform` (of the style or a run) changes the letters, so `layout.text` is the text as it shows. `runs` style ranges of the text (`{ start, end, style }`, UTF-16, the keys a `<Text>`'s phrasing elements set: weight, size, family, style, colour, decoration, baseline shift, transform…). All offsets are UTF-16 of the text as it shows, as JavaScript counts them; an offset inside a surrogate pair is its character's start. A tab reaches the next multiple of `tabSize` spaces (default 8) from its line's start, as CSS sets it, in a `<Text>`, a field and a layout alike.

Layouts follow the fonts: the fonts the app registers (`fontFaces`) are there for layouts made before its first view, and when they or the system's text size (Android's font scale, `TARVE_FONT_SCALE`) change, a layout made earlier answers as laid out again on its next read.

| `TextLayout` | |
|---|---|
| `lines` | Per line: `start`, `end` (its line break included), `x`, `width` (advance), `top`, `bottom`, `baseline`, `ascent`, `descent`; `width` (the widest line's advance, unrounded), `height` (rounded up, as a `<Text>`'s box), `rtl` for the paragraph. |
| `hitTest(x, y)` | The nearest caret position `{ offset, affinity, line }`: at a soft wrap `upstream` is the end of the line before, `downstream` the start of the next; at a direction change, the side the point is on. |
| `caretRect(offset, affinity?)` | The caret's box (a line's height). |
| `selectionRects(start, end)` | The boxes a selection paints: one per line part, a right-to-left run's apart. |
| `moveVisually(position, "left" \| "right", "character" \| "word")` | The caret one step left or right on screen, through right-to-left runs as they show (Parley's visual cursor movement). |
| `nextGrapheme(offset)`, `previousGrapheme(offset)` | The grapheme boundary after or before `offset` (what a caret steps over or Backspace deletes whole: `e` and an accent, a flag, a family emoji), from Parley's clusters: txiki.js and Go have no segmenter. |
| `wordAt(offset)` | `{ start, end }` of the word (or run of spaces or punctuation) around `offset`, as Unicode cuts words: what a double click selects. |
| `setText(text, runs?)`, `setStyle(style)`, `setWidth(width?)` | Relayout under the same handle; `setWidth` breaks again without shaping again. |
| `free()` | Lets go of it at once. Free layouts you are done with: the native layout's memory is not seen by JavaScript's or Go's garbage collector, so one left to be collected may be held long after it is unreachable (a collected layout lets go by itself, through `FinalizationRegistry` and Go's finalizer). |

Bun, Node.js 26.10+ and txiki.js open it through the runtime's FFI (`runtimeHost().ffi`), as the canvas's `measureText`; not Bun on Android. The Go host has the same: `tarve.LayoutText(text, TextLayoutOptions{Style, Runs, Width})` (`Width` a `*float64`: nil unwrapped, 0 or less breaks at every chance, as TypeScript's) returning a `*TextLayout` with `Lines`, `HitTest`, `CaretRect`, `SelectionRects`, `MoveVisually`, `NextGrapheme`, `PreviousGrapheme`, `WordAt`, `SetText`, `SetStyle`, `SetWidth`, `Free`, and `Props{"textClient": tarve.TextClient{…}, "onTextInput": func(tarve.TextInputEvent), "onComposition": func(tarve.CompositionEvent), "onTextCommand": func(tarve.TextCommandEvent)}`.

Incremental relayout is the caller's: lay out per paragraph (per line in a code editor), keep each layout until its text changes, and lay out only the paragraphs in the viewport. A keystroke then relayouts one paragraph, whatever the document's size: `examples/editor-minimal` keeps a layout per visible line and frees the ones that scroll out.

Protocol additions (the version is bumped with the wave): node field `textClient` (with `valueOffset`, `documentLength`, `lines`, `keys`); events `textInput { id, text, range? }`, `composition { id, text, cursor, range? }`, `textCommand { id, command, extend, text?, anchor?, focus? }`, `textKey { id, phase, key, code, text?, repeat, ctrlKey, altKey, shiftKey, metaKey }`, `shortcut`'s `rawKeys`; commands `endComposition { commit }`, `hotkey`'s `menuKey`; `input` actions `imeEnable`, `imePreedit`, `imeCommit`, `imeDisable` (with `cursor`); `inspect`'s `ime`.
