# Platform integration

Spes is a pure Rust workspace. Applications depend on the facade crate `spes`, which re-exports every layer, or on individual crates from the table below. The workspace toolchain is pinned in `rust-toolchain.toml`.

| Crate | Responsibility |
| --- | --- |
| `spes-color` | Color spaces, HDR encoding, wide-gamut conversion |
| `spes-data` | TOML data model, reactive store, templates, rich text |
| `spes-document` | Document parsing, style resolution, menus, actions, animation |
| `spes-geometry` | Geometry primitives and affine transforms |
| `spes-layout` | Incremental Taffy layout, sticky positioning, scroll ranges, bounds |
| `spes-text` | Parley shaping, system and custom font registration, glyph atlas, text editor |
| `spes-image` | Raster, SVG and animated image loading, background worker pipeline, image atlas |
| `spes-paint` | Scene compilation, clipping, layers, effects, hit testing |
| `spes-gpu` | Backend selection, surfaces, HDR format negotiation |
| `spes-render` | GPU-driven renderer, composition, diagnostics, frame capture |
| `spes-input` | Keys, chords, modifiers, gestures |
| `spes-ui` | UI runtime, focus, scrolling, virtual lists, menus, accessibility semantics |
| `spes-transfer` | Clipboard and drag payloads, format negotiation, rich text conversion |
| `spes-platform` | winit runtime, windows, native shell, clipboard, drag and drop, AccessKit |
| `spes` | Facade re-exporting all crates |

## Platform matrix

| Capability | Windows | macOS | Linux |
| --- | --- | --- | --- |
| Graphics backend | DX12 (Vulkan fallback) | Metal | Vulkan |
| Application menu | Native menu bar (muda) | Native application menu (muda) | Client menu bar inside the window |
| Tray icon | Supported | Supported | Supported through StatusNotifierItem where available |
| Clipboard content | Text, HTML, Markdown, RTF, PNG/DIBV5, file list | Text, HTML, RTF, PNG/TIFF, file URL list | Text, HTML, RTF, PNG, file URI list (X11 and Wayland data-control) |
| Clipboard change notification | Native clipboard sequence number | Native pasteboard change count | Native XFixes / Wayland data-control selection events |
| Incoming drag and drop | Native OLE target with text, HTML, PNG/DIBV5, file list | Files through the window backend | Files through the window backend |
| Outgoing drag and drop | Native OLE source with text, HTML, Markdown, PNG/DIBV5, file list | In-app drag events only | In-app drag events only |
| Native file dialog | Native open file, save file and folder dialogs with asynchronous parented results | Native open file, save file and folder dialogs with asynchronous results | XDG Desktop Portal file dialog with asynchronous results |
| External open and reveal | ShellExecuteW for URLs and paths, Explorer for reveal | `open` for URLs and paths, `open -R` for reveal | XDG open and FileManager1/OpenURI portal for reveal |
| Window integration | Runtime fullscreen, icon, bound title, configurable cursor and window status events | Same | Same |

Wayland clipboard support requires a compositor that exposes the data-control protocol, or a working XWayland X11 clipboard. Without either, clipboard operations cannot be created. Native Linux file dialogs require an XDG Desktop Portal backend and use Zenity as a fallback when the portal is unavailable.

## Requirements

- Rust toolchain from `rust-toolchain.toml`.
- Windows: a DX12 capable adapter or the WARP software adapter.
- macOS: Metal support (every supported macOS release).
- Linux: a Vulkan loader and driver (or Mesa software Vulkan such as `mesa-vulkan-drivers`), plus the system libraries required by winit and fontconfig. `fontique` is built with fontconfig support.

## Building and testing

Run the same checks as continuous integration from the repository root:

```text
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo build --workspace --all-features --release --locked
cargo nextest run --workspace --all-features --locked
cargo package --workspace --locked --no-verify
```

Cross-target compilation checks can be run without a display server:

```text
cargo check --workspace --all-features --target x86_64-unknown-linux-gnu
cargo check --workspace --all-features --target x86_64-apple-darwin
```

The real-window regression runs the runtime in its real event loop on the local desktop and verifies swapchain recovery, frame capture, continuous resizing, window constraint clamping and close interception, multi-window rendering with isolated per-window history and command-menu undo/redo, chrome updates, menus, tray, drag events, clipboard negotiation, rich text editing, viewport and container size queries, scroll/view timeline animations, text editing shortcuts, IME preedit rendering and semantic updates:

```text
cargo run --locked -p spes-platform --features automation --bin spes-runtime-automation
```

On a headless Linux machine run it under a virtual X server such as `xvfb-run`. Clipboard round-trip checks run when the session grants clipboard access and are reported as skipped otherwise.

## Embedding

Implement `spes::platform::Application` and start the runtime with `spes::platform::run`. The runtime owns the event loop, GPU device, shared renderer, per-view composition and native shell integration. The application supplies one `Ui` per `ViewId`; documents are parsed with `spes::document::parse_document` or created through `Ui::from_toml`.

The runtime provides:

- multiple views with shared glyph, image and renderer resources;
- frame outcomes and asynchronous frame capture, with device and swapchain recovery on loss, outdated or skipped frames;
- DPI migration, monitor-based frame pacing and window state persistence;
- system theme, backdrop materials, custom titlebar controls and window actions, with runtime window resizing and chrome updates through `RuntimeContext`;
- native or client menus, tray icons, shortcuts and declarative action dispatch, including native menu rebuilds on structural menu changes and active-view switches;
- layout through Taffy with flex wrap, independent row and column gaps, aspect ratio, baseline and self alignment, RTL-aware direction, CSS grid templates, auto tracks, auto flow and line/span placement, sticky positioning constrained to the nearest scroll viewport and containing block, and fixed positioning anchored to the viewport independently of ancestor scrolling and overflow clips;
- size queries declared under `[queries]` with optional `container` node and `min_width`, `max_width`, `min_height`, `max_height` bounds; nodes apply matching `variants` layers in query-name order between base/bound styles and interaction states, with viewport queries tracking the view extent and container queries tracking the named ancestor's content box, re-evaluating from live layout sizes as windows resize, data changes or lists reflow;
- keyframe animations with time, `scroll` and `view` timelines (`container`, `axis`, `range`): scroll timelines follow a scroll container's offset range, view timelines follow a node across the scrollport or viewport cover range, sample without scheduling continuous frames, track reduced motion to their final state and restore the live timeline when reduced motion turns off;
- z-index stacking contexts that order painting, offscreen composition layers, hit testing, scroll targeting, modal scopes and accessibility child traversal consistently, with menus, client menu bars, tooltips and debug overlays rendered as fixed top-level overlay layers;
- anchored popovers through the node `popover` table (`anchor`, `placement`, `offset`, `margin`, `flip`, `shift`, `dismissible`, `focus`, `on_dismiss`): open state binds through `visible`, placement flips and shifts inside viewport margins, paints and composites above ancestor clipping, z-index contexts and opacity layers, tracks anchor scrolling and transforms, dismisses on outside press or Escape with focus restoration, and exposes AccessKit popup ownership and kind;
- automatic toggle bindings for checkbox, radio-group and switch roles with `checked` path writes, `CheckedChanged` events, keyboard and AccessKit activation, and unified `on_change` actions fired from toggle, numeric range, plain text and rich text edits;
- declarative action sequences for data updates, machine emissions and list mutation operations (`push`, `insert`, `remove`, `clear`) that reconcile virtualized lists reactively;
- unified undo and redo history over the store: declarative actions, toggle and selection bindings, numeric range changes, pointer slider drags, and plain and rich text editor commits record path-level mutations; continuous typing in one editor session coalesces through `Store::begin_coalesced_transaction` while structural, clipboard, style, focus and command changes open separate steps; `Ui::undo`/`redo`/`can_undo`/`can_redo`/`undo_label`/`redo_label`/`clear_history` and built-in `undo` and `redo` command actions usable from menus, keymaps and callbacks are supported alongside Cmd/Ctrl+Z, Cmd/Ctrl+Shift+Z and Cmd/Ctrl+Y, emitting `UiEvent::Undo`/`Redo`; history is strictly per view and `Ui`, so windows never share or merge undo timelines, and native menus dispatch to the active view;
- nested virtualized lists where item templates may contain `for_each` lists with independent scope chains, variable item measurement, stable keys and cleanup of nested views when items recycle, plus virtualized grid lists through `columns` and fixed `item_extent` rows with row-anchored scrolling; keyed lists remap mounted nodes by key across reorders to preserve item identity and state, index variable item sizes with a Fenwick prefix tree for logarithmic range and anchor queries, and expose `Ui::scroll_to_item`, `Ui::ensure_item_visible` and `Ui::move_list_item_between`; list nodes marked `reorderable` support pointer drag reordering with a fixed insertion or cell indicator, edge auto-scroll during drag limited by scroll ranges, cross-list moves emitting `UiEvent::MoveItem`, `Alt+Arrow` keyboard and semantic reordering, touch long-press dragging while quick swipes still scroll, an `on_reorder` action invoked for every affected list inside one undo step, the `move` action operation and AccessKit custom move actions, while keyed nodes keep their identity;
- virtualized tables through `for_each` with `table = { columns = [{ field, title, width, min_width, max_width, sortable, editable, filter, validate }], header_height, filter_height, frozen_columns, selectable, row_selectable, resizable_columns, reorderable_columns, column_width }`, `item_extent` row height, `item_key` row identity, and `table_header`, `table_row`, `table_cell` and `table_filter` node templates with scopes exposing `column.field/title/width/sortable/editable/read_only/filterable/index` and cell `value` (and filter `filter`); only visible rows and columns mount with row and column recycling, fixed header and frozen columns stay pinned during two-axis scrolling, sortable headers reorder the bound list with a single undo transaction and expose `aria-sort`, columns resize by dragging header edges or `Ui::set_table_column_width` within per-column limits, reorder by dragging headers or `Ui::move_table_column`, filterable columns bind a data path and render editable filter cells whose queries filter the virtualized rows reactively, rows select by clicking, Shift+Space or semantic selection with `row_selectable` multi-selection state, cells support pointer selection, drag and Shift range selection, keyboard grid navigation with Home/End/Page Up/Down/Ctrl+Home/End, TSV copy/cut/paste through Cmd/Ctrl+C/X/V or the clipboard commands, editable columns enter an inline validated editor with Enter or typing and expose column validation errors through cell state, `ValidationChanged` events and accessibility semantics, and accessibility exposes full row/column counts with true row/column indices while virtualized;
- virtualized trees through `for_each` with `tree = { children, indent, default_expanded }`, `item_extent`, optional `item_key` and a single item template that may bind `expanded = "{item.open}"` or fall back to runtime expansion state; flattened visible rows mount with recycling and indentation padding, expand/collapse by Arrow Left/Right, semantic Expand/Collapse actions or double-click, keyboard tree navigation across visible rows, parents and first children with Home/End, `Ui::scroll_to_item`/`ensure_item_visible` and reactive data updates, and accessibility exposes Tree/TreeItem roles with levels, sibling position/set size, expansion state and incremental tree updates;
- layout box changes on nodes with a tween or spring transition, interpolating position and size while keeping layout, hit testing, clipping, transforms, scroll ranges and semantic bounds synchronized, with reduced motion snapping immediately;
- structured rich text documents bound through the data store (`Value::RichDocument` or TOML `blocks`), rendered and edited with headings, lists, tables, links, paragraph alignment, inline styles, multi-block block conversion, nested list indentation, container-preserving deletion and merging, contextual table row/column commands, cell Tab navigation, header-row toggling, column alignment, table operation undo, rich clipboard round trips and IME preedit composition with caret placement through `RichCommand`; rich documents also expose their heading levels, paragraphs, lists, table rows/cells, links and canonical text selection to the accessibility tree, with focus and next/previous structure navigation actions;
- accessibility relations through node `labelled_by`, `described_by`, `controls`, `owns`, `active_descendant` and `error_message` references, resolved against named document nodes and mapped to AccessKit relation properties while omitting targets outside the active semantic tree;
- accessibility text runs for plain text and rich editors with visual-line bounds, character positions and advance widths, word starts, line links, 255-cluster segmentation, inline typography/color/decoration attributes, canonical selection mapping across runs and document blocks, and equivalent AccessKit text ranges;
- text editing with double-click word selection and triple-click hard-line selection in plain and rich editors, command-modifier word movement and word deletion on Ctrl or Cmd, Cmd/Ctrl clipboard shortcuts on every platform, single-line inputs that reject Enter, sanitize pasted or committed line breaks to spaces, never wrap and scroll horizontally to keep the caret visible, and multiline inputs that preserve paragraphs; placeholder text renders muted in empty plain, password, rich and select fields without being masked or reported as the semantic value; plain and rich editors clip internally when content exceeds their height and scroll vertically to keep the caret visible, drag selection near top or bottom edges auto-scrolls through the content, multiline click and drag hit testing maps to visual lines across wrapped content, touch long-press selects a word and shows draggable start/end selection handles that extend plain or rich selections, built-in `copy`, `cut`, `paste` and `select_all` command actions drive clipboard requests from menus, keymaps and context menus, and editable nodes expose AccessKit custom actions for selecting all, clearing the selection, copying and cutting the selection;
- secure password fields through `role = "password_input"`: text is rendered as masking glyphs both unfocused and while editing with aligned caret, selection and IME preedit geometry, clipboard copy, cut, selection transfer and style inspection are rejected, pasted rich formats degrade to plain text, and Accessibility exposes `PasswordInput` with masking-only values and text runs while keeping selection, value replacement and value setting actions editable against the real stored text;
- numeric range controls for sliders, spin buttons, progress indicators, meters and combo boxes through `value`, `min`, `max`, `step` and `jump` bindings, exposing AccessKit numeric range properties, orientation, increment/decrement and set-value actions with incremental updates, arrow-key stepping, Page Up/Down jumps, Home/End bounds, pointer-dragged sliders with pointer capture, and `on_change` actions with `UiEvent::ValueChanged`;
- TOML date, time and offset/local datetime values load into typed `Value::Date`, `Value::Time` and `Value::DateTime` data, render as ISO 8601 text in templates, participate as scalar select options and sort through table columns, and round-trip through `parse_date`, `parse_time`, `parse_datetime` and `format_date`, `format_time`, `format_datetime`;
- date picker controls through `role = "date_input"` with `value` bound to a data path, optional calendar-date `min`/`max` bounds (date literals, ISO strings or data paths), `week_start`, placeholder display, a viewport-clamped and flipping calendar overlay with month navigation and six-week day grid, keyboard day/week/month/year navigation (arrows, Page Up/Down, Shift+Page Up/Down, Home/End, Ctrl+Home/End), Enter/Space commit, pointer selection, outside/Escape dismissal, single-step `on_change` and undo transactions emitting `UiEvent::DateChanged`, required/bounds validation, and AccessKit `DateInput` semantics with dialog popup ownership, active day, selected day cells and `SetValue` date actions;
- segmented temporal inputs through `role = "time_input"` and `role = "date_time_input"` bound to `Value::Time` and `Value::DateTime` data with ISO formatting, optional `min`/`max` literal or path bounds, placeholder display, focusable click-to-select segments, Left/Right/Home/End segment navigation, Up/Down wrapping adjustment, digit typeahead with auto-advance, Backspace/Delete reset, Enter/Escape session commits, coalesced single-session `on_change` undo transactions emitting `UiEvent::TimeChanged`/`DateTimeChanged`, bounds validation, and AccessKit `TimeInput`/`DateTimeInput` roles with `SetValue`, `Increment` and `Decrement` actions; active editing segments are highlighted in the resolved text spans;
- GIF and APNG images decode complete frame sequences with per-frame delays and loop counts in the background worker, share the image memory budget with lazy re-decode after eviction and hot reload replacement, drive playback from the motion clock with `Ui::set_image_playing`/`image_playing`/`image_frame`, switch atlas entries per frame while keeping cached fragments in sync, and converge to the first frame while reduced motion is active;
- node event handlers `on_focus`, `on_blur`, `on_hover`, `on_leave`, `on_scroll` and `on_submit` alongside existing click/change/drop/reorder handlers, dispatched for state transitions to the nearest ancestor declaring the event with an `event` payload scope (`type`, `target`, scroll `x`/`y`/`limit_x`/`limit_y`, submit `valid`) readable from action values, plus form submission through the built-in `submit` command or Enter in a single-line input: valid forms dispatch `on_submit` and `UiEvent::Submit`, invalid forms focus the first invalid descendant and report `UiEvent::Submit { valid: false }`;
- select-only combobox controls through `role = "select"` with `options` bound to a data path or literal array of scalars or `{ label, value, disabled }` tables, `value` bound to the selected scalar or list with `multiselectable`, placeholder display, opening on click/Enter/Space, keyboard navigation that skips disabled options with Home/End/Page Up/Down, typeahead cycling, pointer hover and click selection, Escape and outside-click dismissal, viewport-clamped and flipping listbox composition anchored to the control, single-step `on_change` and undo transactions emitting `UiEvent::SelectChanged`, `required` validation with `UiEvent::ValidationChanged`, and AccessKit ComboBox/ListBox/Option semantics with popup ownership, active descendant and selection states; toggle nodes also accept `required` validation;
- asynchronous clipboard and drag payloads with format negotiation;
- asynchronous native file dialogs for opening files, saving files and picking folders, parented to a view and returning selections or cancellation through `SystemEvent`, plus asynchronous open URL, open path and reveal path operations;
- declarative `[window]` title templates bound to the data store and icon resources, logical `min_width`/`min_height`/`max_width`/`max_height`, `resizable`, `always_on_top` and `on_close` interception actions, mirrored by `WindowOptions::constraints` (`WindowConstraints`) as defaults; the runtime synchronizes title, icon and constraints, clamps programmatic resizes to the effective bounds, routes OS close requests and `WindowAction::Close` through the close action without closing until the application force-closes, and supports fullscreen and restore controls, configurable node cursor styles with inheritance and text-input defaults, and `WindowStatus` updates carrying title, icon, fullscreen, maximized, focus, scale factor, geometry, monitor details and effective constraints, including windowed geometry persistence across fullscreen;
- linear, radial and conic gradients on rounded rectangles, with per-stop colors and interpolation across state transitions and animations;
- per-edge border widths, per-side border colors and per-side `border_style` with `solid`, `dashed` and `dotted` strokes traced continuously around rounded corners with antialiased dashes and dots, clipped inner radii derived from the widest adjacent edges, translucent borders composited over the background fill, and transitions, keyframes and theme bindings interpolating all four sides;
- outer and inset box shadows sharing offset, blur, spread and color, with inset shadows clipped to the rounded padding box beneath content and transitions interpolating same-kind shadows or crossfading between outer and inset shadows;
- color filter chains (`brightness`, `contrast`, `saturate`, `grayscale`, `sepia`, `invert`, `hue_rotate`) on node layers and backdrop shapes, composited in sRGB on the linear render pipeline;
- 2D transforms with `skew_x`, `skew_y` and length or percentage `transform_origin_x`/`transform_origin_y`, synchronized across layout bounds, hit testing, clipping, paint, compositing and scroll timelines; state transitions and keyframes interpolate background, border, radius, color, opacity, layer blur, transform values including skew, `box_shadow`, `filter`, `backdrop_blur` and `backdrop_filter`;
- text justification, letter and word spacing, line clamping and ellipsis truncation with width-aware fitting;
- hover and focus tooltips with a show delay, viewport edge flipping and horizontal shifting, Escape dismissal and AccessKit tooltip semantics;
- physics-based scrolling with draggable scrollbar thumbs, track paging, wheel and touch scrolling, keyboard Page Up, Page Down, Home and End scrolling for the focused scroll container, and nested wheel scroll chaining that hands leftover delta to ancestor scroll containers unless `overscroll_behavior` is `contain` or `none`, with rubber-band overscroll suppressed by `none` and reduced motion clamping immediately;
- typed scroll snapping on either or both axes with proximity or mandatory strictness, start/center/end alignment, scroll padding, scroll margins, physics-driven settle targets and immediate snapping under reduced motion;
- application font registration through `TextEngine`, `UiResources` or `Ui`, including family aliases, invalid-font rejection, shape cache clearing and shared layout, editor and atlas refresh across views;
- modal nodes that confine pointer hit testing, drops, scroll targeting and Tab focus to the topmost visible modal subtree, restore previous focus when dismissed, exclude background content from semantics, and expose the AccessKit modal state;
- AccessKit semantic tree updates on demand.

Platform capabilities that differ between operating systems are selected automatically by `spes-platform`. No per-machine configuration is required.
