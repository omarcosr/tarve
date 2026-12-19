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
