use spes_color::Color;
use spes_data::{Path, Value};
use spes_document::{ColorScheme, CursorStyle, ResolvedMenuEntry, parse_document};
use spes_geometry::{Point, Size};
use spes_image::{ImageData, ImageSource};
use spes_platform::automation::{SurfaceFault, os_clipboard_available};
use spes_platform::{
    Application, AttentionRequest, BackdropMaterial, ClipboardEvent, ClipboardRequestId, DragEvent,
    FileDialogResult, FrameOutcome, MessageDialogResult, NotificationResult, RuntimeContext,
    RuntimeEvent, SystemEvent, SystemRequestId, TaskbarOperation, TaskbarProgress, TaskbarResult,
    ThemePreference, TrayOptions, ViewId, WindowChrome, WindowConstraints, WindowOptions,
    WindowStatus, native_app_menu_supported, run,
};
use spes_render::{CapturedFrame, FrameStats};
use spes_transfer::{DropEffect, TransferData, TransferFormats, TransferImage};
use spes_ui::{
    ImeEvent, Key, KeyInput, KeyState, Modifiers, NamedKey, RichCommand, SemanticAction,
    SemanticId, Ui, UiEvent,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const MAIN_TITLE: &str = "Spes Automation Main";
const SECONDARY_TITLE: &str = "Spes Automation Secondary";
const WAIT_LIMIT: u32 = 600;

const MAIN_DOCUMENT: &str = r##"
app_menu = "main"

[window]
title = "Spes {count}"
icon = "app-icon"
min_width = 480
min_height = 360
max_width = 900
max_height = 720
resizable = true
always_on_top = false
on_close = "close_guard"

[view_transition]
duration_ms = 800
easing = "linear"

[data]
count = 0
dropped = false
draft = "Hello world"
close_guarded = false
timer_count = 0
field_text = "Hi"
card_left = 520
panel_open = true
panel_opacity = 1.0

[data.note]
blocks = [
    { kind = "heading", level = 1, runs = [{ text = "Title" }] },
    { kind = "paragraph", runs = [
        { text = "See " },
        { text = "site", link = "https://spes.dev" },
    ] },
    { kind = "table", alignments = ["left", "right"], rows = [
        { cells = [
            { header = true, blocks = [{ kind = "paragraph", runs = [{ text = "A" }] }] },
            { header = true, blocks = [{ kind = "paragraph", runs = [{ text = "B" }] }] },
        ] },
        { cells = [
            { blocks = [{ kind = "paragraph", runs = [{ text = "C" }] }] },
            { blocks = [{ kind = "paragraph", runs = [{ text = "D" }] }] },
        ] },
    ] },
]

[theme]
css_tone = "#00ff00"

[actions]
increment = { add = { path = "count", by = 1 } }
add_five = { add = { path = "count", by = 5 } }
drop_mark = { set = { path = "dropped", value = true } }
close_guard = { set = { path = "close_guarded", value = true } }
timer_tick = { add = { path = "timer_count", by = 1 } }

[timers.pulse]
delay_ms = 16
interval_ms = 250
action = "timer_tick"

[animations.scrub]
timeline = { kind = "scroll", container = "timeline_scroll", axis = "vertical" }
easing = "linear"
keyframes = [
    { at = 0.0, opacity = 0.0 },
    { at = 1.0, opacity = 1.0 },
]

[animations.reveal]
timeline = { kind = "view", container = "timeline_scroll", axis = "vertical" }
easing = "linear"
keyframes = [
    { at = 0.0, translate_x = 0.0 },
    { at = 1.0, translate_x = 40.0 },
]

[queries.compact_viewport]
max_width = 680

[queries.compact_card]
container = "query_card"
max_width = 400

[queries.auto_stuck]
container = "auto_header"
stuck = "top"

[queries.auto_scrollable]
container = "auto_scroll"
scrollable = "bottom"

[queries.css_landscape]
orientation = "landscape"
min_aspect_ratio = "1/1"

[queries.css_dark]
color_scheme = "dark"

[menus.main]
items = [
    { label = "Increment", action = "increment", shortcut = "Ctrl+I", enabled = true },
    { separator = true },
    { label = "More", items = [
        { label = "Add Five", action = "add_five", enabled = true },
    ] },
]

[menus.tray]
items = [
    { label = "Increment", action = "increment", enabled = true },
    { label = "Drop", action = "drop_mark", checked = "{dropped}" },
]

[ui]
width = "100%"
height = "100%"
direction = "column"
background = "#18202c"

[[ui.children]]
name = "titlebar"
window_action = "drag"
cursor = "grab"
width = "100%"
height = 32
background = "#243040"

[[ui.children]]
name = "editor"
role = "multiline_text_input"
text = "{note}"
width = "100%"
height = 220
color = "#ffffff"
font_size = 16
background = "#101820"

[[ui.children]]
name = "drop"
drop_target = true
on_drop = "drop_mark"
cursor = "copy"
width = "100%"
height = 80
background = "#203040"

[[ui.children]]
name = "source"
drag_source = { text = "source text", html = "<b>source text</b>" }
cursor = "grab"
width = "100%"
height = 40
background = "#304050"

[[ui.children]]
name = "draft"
role = "text_input"
text = "{draft}"
position = "absolute"
left = 10
top = 64
width = 180
height = 28
color = "#ffffff"
font_size = 16
background = "#182838"
pointer = true
focusable = true

[[ui.children]]
name = "cursor_probe"
position = "absolute"
left = 220
top = 64
width = 40
height = 28
pointer = true
cursor = "pointer"
cursor_image = "app-icon"
cursor_hotspot_x = 3
cursor_hotspot_y = 5

[[ui.children]]
name = "query_card"
width = "60%"
height = 24
background = "#101010"

[[ui.children.children]]
name = "query_child"
width = 20
height = 20
background = "#ff0000"

[ui.children.children.variants.compact_card]
background = "#00ff00"

[[ui.children]]
name = "responsive_box"
width = "100%"
height = 20
background = "#ff0000"

[ui.children.variants.compact_viewport]
background = "#00ff00"

[[ui.children]]
name = "timeline_scroll"
width = "100%"
height = 60
direction = "column"
overflow = "scroll"
background = "#0a1420"

[[ui.children.children]]
name = "timeline_spacer"
width = "100%"
height = 60
flex_shrink = 0

[[ui.children.children]]
name = "timeline_target"
width = "100%"
height = 40
flex_shrink = 0
animation = "reveal"
background = "#203040"

[[ui.children.children]]
name = "timeline_tail"
width = "100%"
height = 80
flex_shrink = 0

[[ui.children]]
name = "timeline_indicator"
position = "fixed"
right = 16
top = 40
width = 12
height = 12
animation = "scrub"
background = "#ffffff"

[[ui.children]]
name = "overlay_badge"
position = "fixed"
right = 10
bottom = 10
z_index = 50
width = 24
height = 24
pointer = true
background = "#ff00ff"

[[ui.children]]
name = "modern_grid"
position = "absolute"
left = 300
top = 64
width = 200
height = 60
display = "grid"
grid_template_columns = ["60", "1fr"]
grid_template_rows = ["20", "1fr"]
grid_template_areas = ["header header", "sidebar main"]

[[ui.children.children]]
name = "grid_header"
grid_area = "header"
background = "oklch(70% 0.15 180)"

[[ui.children.children]]
name = "grid_sidebar"
grid_area = "sidebar"
background = "#112233"

[[ui.children.children]]
name = "grid_main"
grid_area = "main"
background = "color-mix(in srgb, #ff0000, #0000ff)"

[[ui.children]]
name = "scheme_swatch"
position = "absolute"
left = 520
top = 64
width = 24
height = 24
background = "light-dark(#ff0000, #0000ff)"

[[ui.children]]
name = "hdr_swatch"
position = "absolute"
left = 548
top = 64
width = 24
height = 24
background = "color(rec2100-pq 0.58069 0.58069 0.58069)"

[[ui.children]]
name = "missing_swatch"
position = "absolute"
left = 576
top = 64
width = 24
height = 24
background = "color-mix(in srgb, rgb(none 255 0), rgb(255 none 0))"

[[ui.children]]
name = "subgrid_parent"
position = "absolute"
left = 520
top = 100
width = 160
height = 40
display = "grid"
grid_template_columns = ["40", "1fr"]
grid_template_rows = ["20", "20"]
column_gap = 8

[[ui.children.children]]
name = "subgrid_wrap"
grid_column = "1 / 3"
grid_row = "1 / 3"
display = "grid"
grid_template_columns = "subgrid"
grid_template_rows = "subgrid"

[[ui.children.children.children]]
name = "subgrid_a"
grid_column = "1"
grid_row = "1"
background = "#112233"

[[ui.children.children.children]]
name = "subgrid_b"
grid_column = "2"
grid_row = "2"
background = "#334455"

[[ui.children]]
name = "anchor_probe"
position = "absolute"
left = 520
top = 230
width = 80
height = 24
anchor_name = "--probe"

[[ui.children]]
name = "anchor_target"
position = "absolute"
position_anchor = "--probe"
left = "anchor(left)"
top = "anchor(bottom)"
width = "anchor-size(--probe width)"
height = 20
clip_path = "circle(50% at 50% 50%)"
radius = 8
corner_shape = "bevel"
text = "probe"
text_transform = "uppercase full-width"
text_indent = "4px"
wrap = "word"
overflow_wrap = "anywhere"
word_break = "normal"
line_break = "loose"

[[ui.children]]
name = "area_target"
position = "absolute"
position_anchor = "--probe"
position_area = "top"
margin = { bottom = 6 }
width = 80
height = 20

[[ui.children]]
name = "shape_math_probe"
position = "absolute"
left = 600
top = 230
width = 100
height = 40
pointer = true
clip_path = "shape(from calc(10px + 10%) 0, curve by calc(80% - 10px) 0 with 50% -50% from start / 50% 0 from origin, close)"

[[ui.children]]
name = "field_probe"
role = "text_input"
text = "{field_text}"
field_sizing = "content"
position = "absolute"
left = 520
top = 150
font_size = 14

[[ui.children]]
name = "entry_panel"
position = "absolute"
left = 520
top = 190
width = 40
height = 24
background = "#445566"
visible = "{panel_open}"
opacity = "{panel_opacity}"
transition = { duration_ms = 100, easing = "linear", allow_discrete = true }
starting_style = { opacity = 0.0, translate_y = 8.0 }

[[ui.children]]
name = "view_card"
position = "absolute"
left = "{card_left}"
top = 230
width = 30
height = 20
background = "#abcdef"
view_transition_name = "card"
pointer = true

[[ui.children]]
name = "repeat_grid"
position = "absolute"
left = 300
top = 270
width = 210
height = 20
display = "grid"
grid_template_columns = ["repeat(3, 1fr)"]

[[ui.children.children]]
name = "repeat_a"
height = 20

[[ui.children.children]]
name = "repeat_b"
height = 20

[[ui.children.children]]
name = "repeat_c"
height = 20

[[ui.children]]
name = "repeating_swatch"
position = "absolute"
left = 520
top = 270
width = 40
height = 20
background = { kind = "repeating_linear", direction = "horizontal", stops = [
    { position = 0.0, color = "#ff0000" },
    { position = 0.25, color = "#0000ff" },
] }

[[ui.children]]
name = "contrast_probe"
position = "absolute"
left = 570
top = 270
width = 40
height = 20
text = "x"
color = "contrast-color(light-dark(#ffffff, #000000))"

[[ui.children]]
name = "balance_probe"
position = "absolute"
left = 620
top = 270
width = 80
height = 40
text = "balanced heading words"
wrap = "balance"

[[ui.children]]
name = "auto_scroll"
position = "absolute"
left = 570
top = 310
width = 120
height = 60
direction = "column"
overflow = "scroll"

[[ui.children.children]]
name = "auto_header"
width = 120
height = 20
flex_shrink = 0
position = "sticky"
top = 0
background = "#ff0000"

[ui.children.children.variants.auto_stuck]
background = "#00ff00"

[[ui.children.children]]
name = "auto_body"
width = 120
height = 120
flex_shrink = 0
background = "#0000ff"

[[ui.children]]
name = "css_vars_probe"
position = "absolute"
left = 640
top = 190
width = 60
height = 24
font_size = 15
color = "$css_tone"
background = "var(--surface)"
padding = "var(--pad)"
border_width = 2
border_color = "$css_tone"
variables = { surface = "#aa3311", pad = 6 }

[[ui.children.children]]
name = "css_vars_child"
text = "v"
width = 20
height = 10

[[ui.children]]
name = "css_pref_probe"
position = "absolute"
left = 640
top = 220
width = 40
height = 20
background = "#111111"

[ui.children.variants.css_dark]
background = "#222222"

[ui.children.variants.css_landscape]
width = 48

[[ui.children]]
name = "css_text_parent"
position = "absolute"
left = 640
top = 250
width = 80
height = 24
font_size = 20
font_weight = 700
color = "#abcdef"
visibility = "hidden"
pointer = true
background = "#112233"

[[ui.children.children]]
name = "css_text_child"
text = "x"
position = "absolute"
left = 0
top = 0
width = 20
height = 20
visibility = "visible"
pointer = true

[[ui.children]]
name = "css_pe_barrier"
position = "absolute"
left = 640
top = 282
width = 60
height = 20
pointer = true
pointer_events = "none"
background = "#333333"

[[ui.children.children]]
name = "css_pe_inside"
position = "absolute"
left = 4
top = 4
width = 16
height = 12
pointer = true
pointer_events = "auto"
background = "#444444"

[[ui.children]]
name = "css_order_row"
position = "absolute"
left = 300
top = 330
width = 180
height = 20
direction = "row"

[[ui.children.children]]
name = "css_order_a"
width = 60
height = 20
order = 2
background = "#aa0000"

[[ui.children.children]]
name = "css_order_b"
width = 60
height = 20
order = -1
background = "#00aa00"
"##;

const UPDATED_MENUS: &str = r##"
[actions]
increment = { add = { path = "count", by = 1 } }
add_five = { add = { path = "count", by = 5 } }
drop_mark = { set = { path = "dropped", value = true } }

[menus.main]
items = [
    { label = "Add Five", action = "add_five", enabled = true },
    { label = "Increment", action = "increment", shortcut = "Ctrl+I", enabled = true },
    { label = "More", items = [
        { label = "Mark", action = "drop_mark", checked = "{dropped}" },
    ] },
]

[menus.tray]
items = [
    { label = "Add Five", action = "add_five", enabled = true },
    { label = "Increment", action = "increment", enabled = true },
]

[ui]
width = 100
height = 100
"##;

const TRAY_UPDATED_MENUS: &str = r##"
[actions]
increment = { add = { path = "count", by = 1 } }
add_five = { add = { path = "count", by = 5 } }
drop_mark = { set = { path = "dropped", value = true } }

[menus.main]
items = [
    { label = "Add Five", action = "add_five", enabled = true },
    { label = "Increment", action = "increment", shortcut = "Ctrl+I", enabled = true },
    { label = "Undo", action = "undo", enabled = true },
    { label = "Redo", action = "redo", enabled = true },
]

[menus.tray]
items = [
    { label = "Increment", action = "increment", enabled = true },
    { label = "Drop", action = "drop_mark", checked = "{dropped}" },
]

[ui]
width = 100
height = 100
"##;

const SECONDARY_DOCUMENT: &str = r##"[data]
total = 0

[actions.bump]
add = { path = "total", by = 1 }

[ui]
width = "100%"
height = "100%"
background = "#f2f2f2"

[[ui.children]]
name = "label"
width = "100%"
height = 80
text = "Secondary window"
color = "#101010"
font_size = 20
"##;

const RESIZE_SEQUENCE: [(u32, u32); 4] = [(700, 500), (760, 540), (640, 420), (720, 560)];

#[derive(Debug, Default)]
struct Report {
    failures: Vec<String>,
    outcomes: Vec<FrameOutcome>,
    captures: Vec<(u32, u32)>,
    closed: Vec<u32>,
    clipboard_skipped: bool,
    completed: bool,
}

impl Report {
    fn check(&mut self, condition: bool, message: impl Into<String>) {
        if !condition {
            self.failures.push(message.into());
        }
    }
}

struct ViewSlot {
    ui: Ui,
    frames: u32,
}

struct Automation {
    report: Arc<Mutex<Report>>,
    context_slot: Arc<Mutex<Option<RuntimeContext>>>,
    views: HashMap<ViewId, ViewSlot>,
    main: Option<ViewId>,
    secondary: Option<ViewId>,
    phase: u32,
    attempts: u32,
    resize_index: usize,
    requested_resize: Option<(u32, u32)>,
    resize_offset: Option<f32>,
    stability_frames: u32,
    tray_stage: u8,
    capture_phase: u32,
    reference_capture: Option<(u32, u32, Vec<u8>)>,
    clipboard_read: Option<ClipboardRequestId>,
    clipboard_formats: Option<ClipboardRequestId>,
    clipboard_ok: bool,
    formats_ok: bool,
    expected_clipboard: Option<TransferData>,
    drag_over_seen: bool,
    drop_seen: bool,
    actions_seen: Vec<String>,
    system_sent: Vec<SystemRequestId>,
    system_events: Vec<SystemEvent>,
    window_status: Option<WindowStatus>,
    secondary_status: Option<WindowStatus>,
    constraint_stage: u8,
    history_before: i64,
    initial_size: Option<(u32, u32)>,
    fullscreen_frames: u32,
    file_path: PathBuf,
    tray_supported: bool,
    clipboard_available: bool,
}

impl Automation {
    fn new(
        report: Arc<Mutex<Report>>,
        context_slot: Arc<Mutex<Option<RuntimeContext>>>,
        file_path: PathBuf,
    ) -> Self {
        Self {
            report,
            context_slot,
            views: HashMap::new(),
            main: None,
            secondary: None,
            phase: 0,
            attempts: 0,
            resize_index: 0,
            requested_resize: None,
            resize_offset: None,
            stability_frames: 0,
            tray_stage: 0,
            capture_phase: 0,
            reference_capture: None,
            clipboard_read: None,
            clipboard_formats: None,
            clipboard_ok: true,
            formats_ok: true,
            expected_clipboard: None,
            drag_over_seen: false,
            drop_seen: false,
            actions_seen: Vec::new(),
            system_sent: Vec::new(),
            system_events: Vec::new(),
            window_status: None,
            secondary_status: None,
            constraint_stage: 0,
            history_before: 0,
            initial_size: None,
            fullscreen_frames: 0,
            file_path,
            tray_supported: native_app_menu_supported(),
            clipboard_available: os_clipboard_available(),
        }
    }

    fn check(&mut self, condition: bool, message: impl Into<String>) {
        let mut report = self.report.lock().expect("report lock");
        report.check(condition, message);
    }

    fn advance(&mut self, phase: u32) {
        self.phase = phase;
        self.attempts = 0;
    }

    fn wait_redraw(&mut self, context: &RuntimeContext, view: ViewId, label: &str) {
        self.attempts += 1;
        if self.attempts > WAIT_LIMIT {
            self.check(false, format!("timed out waiting for {label}"));
            for id in self.views.keys().copied().collect::<Vec<_>>() {
                context.close_window(id);
            }
            return;
        }
        context.request_redraw(view);
    }

    fn count(&self, view: ViewId) -> i64 {
        self.views
            .get(&view)
            .expect("the view exists")
            .ui
            .store()
            .expect(&Path::parse("count"))
            .as_int()
    }

    fn dropped(&self, view: ViewId) -> bool {
        self.views
            .get(&view)
            .expect("the view exists")
            .ui
            .store()
            .expect(&Path::parse("dropped"))
            .as_bool()
    }

    fn close_guarded(&self, view: ViewId) -> bool {
        self.views
            .get(&view)
            .expect("the view exists")
            .ui
            .store()
            .expect(&Path::parse("close_guarded"))
            .as_bool()
    }

    fn secondary_total(&self, view: ViewId) -> i64 {
        self.views
            .get(&view)
            .expect("the secondary view exists")
            .ui
            .store()
            .expect(&Path::parse("total"))
            .as_int()
    }

    fn check_system_events(&mut self, view: ViewId) {
        let requests = self.system_sent.clone();
        if requests.len() != 7 {
            self.check(false, "the automation issues the system requests");
            return;
        }
        let expected = [
            (
                requests[0],
                SystemEvent::Dialog {
                    request: requests[0],
                    view,
                    result: FileDialogResult::Selected(vec![self.file_path.clone()]),
                },
                "the file dialog callback returns the selected path",
            ),
            (
                requests[1],
                SystemEvent::Dialog {
                    request: requests[1],
                    view,
                    result: FileDialogResult::Cancelled,
                },
                "the file dialog callback reports cancellation",
            ),
            (
                requests[2],
                SystemEvent::MessageDialog {
                    request: requests[2],
                    view,
                    result: MessageDialogResult::Yes,
                },
                "the message dialog callback returns the pressed button",
            ),
            (
                requests[3],
                SystemEvent::OpenUrl {
                    request: requests[3],
                    view,
                    result: Ok(()),
                },
                "the external open URL callback reports completion",
            ),
            (
                requests[4],
                SystemEvent::RevealPath {
                    request: requests[4],
                    view,
                    result: Ok(()),
                },
                "the reveal path callback reports completion",
            ),
            (
                requests[5],
                SystemEvent::Notification {
                    request: requests[5],
                    view,
                    result: NotificationResult::Activated {
                        action: Some("open".to_string()),
                    },
                },
                "the notification callback reports the invoked action",
            ),
            (
                requests[6],
                SystemEvent::Taskbar {
                    request: requests[6],
                    view,
                    operation: TaskbarOperation::Progress(TaskbarProgress::Normal(0.5)),
                    result: TaskbarResult::Applied,
                },
                "the taskbar callback reports the applied operation",
            ),
        ];
        for (request, event, message) in expected {
            self.check(
                self.system_events
                    .iter()
                    .any(|received| received.request() == request && received == &event),
                message,
            );
        }
    }

    fn drive_main(&mut self, view: ViewId, stats: &FrameStats, context: &mut RuntimeContext) {
        self.check(
            stats.instances > 0,
            "the real window frame renders scene instances",
        );
        match self.phase {
            0 => {
                let (scheme, viewport, instances) = {
                    let ui = &self.views.get(&view).expect("the main view exists").ui;
                    (
                        ui.color_scheme(),
                        ui.viewport(),
                        ui.scene().instances().len(),
                    )
                };
                self.check(
                    scheme == ColorScheme::Dark,
                    "the dark chrome preference applies to the main view",
                );
                self.check(
                    instances > 0 && viewport.width > 0.0 && viewport.height > 0.0,
                    "the main view renders its document",
                );
                self.check(
                    self.window_status.as_ref().is_some_and(|status| {
                        status.title == "Spes 0" && status.icon == Some((16, 16))
                    }),
                    "the runtime applies the bound document title and icon on window creation",
                );
                self.check(
                    self.window_status
                        .as_ref()
                        .is_some_and(|status| status.constraints == document_constraints()),
                    "the runtime applies document window constraints and close interception",
                );
                context.request_capture(view);
                self.capture_phase = 1;
                self.advance(1);
            }
            1 | 2 => {}
            3 => {
                let count_target = if native_app_menu_supported() { 1 } else { 0 };
                if !(self.count(view) == count_target
                    && self.dropped(view)
                    && self.clipboard_ok
                    && self.formats_ok
                    && self.drag_over_seen
                    && self.drop_seen
                    && self.system_events.len() >= self.system_sent.len())
                {
                    self.wait_redraw(context, view, "menu, drop, clipboard and system events");
                    return;
                }
                let menus = parse_document(UPDATED_MENUS).document.menus().clone();
                let mut client_checks = Vec::new();
                {
                    let slot = self.views.get_mut(&view).expect("the main view exists");
                    slot.ui.document_mut().set_menus(menus);
                    slot.ui.update();
                    if !native_app_menu_supported() {
                        let state = slot.ui.app_menu_state().expect("the client menu resolves");
                        let ResolvedMenuEntry::Item(first) = &state.items[0] else {
                            panic!("the updated menu starts with an item");
                        };
                        client_checks.push((
                            first.action == "add_five",
                            "the client menu bar picks up replaced document menus",
                        ));
                        client_checks.push((
                            slot.ui.client_menu_bar_visible(),
                            "the client menu bar remains visible after the rebuild",
                        ));
                        client_checks
                            .push((slot.ui.open_menu_bar(), "the rebuilt client menu bar opens"));
                        client_checks
                            .push((slot.ui.menu_open(), "the client menu overlay is active"));
                        slot.ui.close_menu();
                    }
                }
                for (condition, message) in client_checks {
                    self.check(condition, message);
                }
                self.advance(4);
                context.request_redraw(view);
            }
            4 => {
                if native_app_menu_supported() {
                    context.trigger_menu("app:main/0");
                }
                self.advance(5);
                context.request_redraw(view);
            }
            5 => {
                let target = if native_app_menu_supported() { 6 } else { 0 };
                if self.count(view) != target {
                    self.wait_redraw(context, view, "rebuilt native menu action");
                    return;
                }
                if native_app_menu_supported() {
                    self.check(
                        self.actions_seen.iter().any(|name| name == "add_five"),
                        "the rebuilt menu dispatches its new action",
                    );
                }
                if self.tray_supported {
                    let icon = tray_icon();
                    context.set_tray(TrayOptions::new("Spes automation", icon).with_menu("tray"));
                    context.send(RuntimeEvent::Wake);
                    self.advance(6);
                } else {
                    self.advance(8);
                    context.request_redraw(view);
                }
            }
            6 => {
                context.trigger_menu("tray:tray/0");
                self.advance(7);
                context.request_redraw(view);
            }
            7 => {
                if self.tray_stage == 0 {
                    if self.count(view) != 11 {
                        self.wait_redraw(context, view, "tray menu action");
                        return;
                    }
                    let menus = parse_document(TRAY_UPDATED_MENUS).document.menus().clone();
                    let slot = self.views.get_mut(&view).expect("the main view exists");
                    slot.ui.document_mut().set_menus(menus);
                    slot.ui.update();
                    self.tray_stage = 1;
                    context.request_redraw(view);
                    return;
                }
                if self.tray_stage == 1 {
                    context.trigger_menu("tray:tray/0");
                    self.tray_stage = 2;
                    context.request_redraw(view);
                    return;
                }
                if self.count(view) != 12 {
                    self.wait_redraw(context, view, "rebuilt tray menu action");
                    return;
                }
                self.advance(8);
                context.request_redraw(view);
            }
            8 => {
                let target = RESIZE_SEQUENCE[self.resize_index];
                let viewport = self.views.get(&view).expect("main exists").ui.viewport();
                let width_matches = (viewport.width - target.0 as f32).abs() <= 2.0;
                let height_matches = match self.resize_offset {
                    Some(offset) => (viewport.height - (target.1 as f32 + offset)).abs() <= 2.0,
                    None => {
                        viewport.height >= target.1 as f32 - 2.0
                            && viewport.height <= target.1 as f32 + 64.0
                    }
                };
                if width_matches && height_matches {
                    if self.resize_offset.is_none() {
                        self.resize_offset = Some(viewport.height - target.1 as f32);
                    }
                    self.check_query_variants(view);
                    self.resize_index += 1;
                    self.requested_resize = None;
                    if self.resize_index == RESIZE_SEQUENCE.len() {
                        context.inject_surface_fault(view, Some(SurfaceFault::Outdated));
                        self.advance(9);
                        return;
                    }
                }
                let next = RESIZE_SEQUENCE[self.resize_index];
                if self.requested_resize != Some(next) {
                    context.resize_window(view, next.0, next.1);
                    self.requested_resize = Some(next);
                }
                self.wait_redraw(context, view, "continuous window resize");
            }
            9 => {
                let outcomes = self.report.lock().expect("report lock").outcomes.clone();
                self.check(
                    outcomes.contains(&FrameOutcome::Outdated),
                    "an outdated surface reconfigures and continues rendering",
                );
                self.check(
                    outcomes.contains(&FrameOutcome::Rendered),
                    "the outdated surface renders after recovery",
                );
                context.inject_surface_fault(view, Some(SurfaceFault::Lost));
                self.advance(10);
            }
            10 => {
                let outcomes = self.report.lock().expect("report lock").outcomes.clone();
                self.check(
                    outcomes.contains(&FrameOutcome::Lost),
                    "a lost surface recreates and continues rendering",
                );
                context.inject_surface_fault(view, Some(SurfaceFault::Skipped));
                self.advance(11);
            }
            11 => {
                let outcomes = self.report.lock().expect("report lock").outcomes.clone();
                self.check(
                    outcomes.contains(&FrameOutcome::Skipped),
                    "a skipped frame recovers on the next redraw",
                );
                context.open_window(secondary_options());
                self.advance(12);
                context.request_redraw(view);
            }
            12 => {
                let ready = self.secondary.is_some_and(|secondary| {
                    self.views
                        .get(&secondary)
                        .is_some_and(|slot| slot.frames > 0)
                });
                if !ready {
                    self.wait_redraw(context, view, "secondary window first frame");
                    return;
                }
                let secondary = self.secondary.expect("the secondary view exists");
                let Some(secondary_status) = self.secondary_status.clone() else {
                    self.wait_redraw(context, view, "secondary window constraints");
                    return;
                };
                self.check(
                    secondary_status.constraints == secondary_constraints(),
                    "the secondary window applies WindowOptions constraints",
                );
                let main_before = self.count(view);
                let (
                    after_two,
                    secondary_undo,
                    after_undo,
                    secondary_redo,
                    after_redo,
                    secondary_undo_again,
                    secondary_final,
                ) = {
                    let slot = self
                        .views
                        .get_mut(&secondary)
                        .expect("the secondary view exists");
                    slot.ui.invoke_action("bump", None);
                    slot.ui.invoke_action("bump", None);
                    let after_two = slot.ui.store().expect(&Path::parse("total")).as_int();
                    let secondary_undo = slot.ui.undo();
                    let after_undo = slot.ui.store().expect(&Path::parse("total")).as_int();
                    let secondary_redo = slot.ui.redo();
                    let after_redo = slot.ui.store().expect(&Path::parse("total")).as_int();
                    let secondary_undo_again = slot.ui.undo();
                    let secondary_final = slot.ui.store().expect(&Path::parse("total")).as_int();
                    (
                        after_two,
                        secondary_undo,
                        after_undo,
                        secondary_redo,
                        after_redo,
                        secondary_undo_again,
                        secondary_final,
                    )
                };
                self.check(
                    after_two == 2
                        && secondary_undo
                        && after_undo == 1
                        && secondary_redo
                        && after_redo == 2
                        && secondary_undo_again
                        && secondary_final == 1,
                    "the secondary window keeps its own undo and redo history",
                );
                let (main_undo, main_redo, main_after) = {
                    let slot = self.views.get_mut(&view).expect("the main view exists");
                    let main_undo = slot.ui.undo();
                    let main_redo = slot.ui.redo();
                    let main_after = slot.ui.store().expect(&Path::parse("count")).as_int();
                    (main_undo, main_redo, main_after)
                };
                let secondary_after_main = self.secondary_total(secondary);
                self.check(
                    main_undo && main_redo && main_after == main_before,
                    "the main window undo and redo stay on its own history",
                );
                self.check(
                    secondary_after_main == secondary_final,
                    "the main window history does not cross into the secondary window",
                );
                let scheme = self
                    .views
                    .get(&secondary)
                    .expect("secondary exists")
                    .ui
                    .color_scheme();
                self.check(
                    scheme == ColorScheme::Light,
                    "the secondary window uses its light chrome preference",
                );
                let chrome = WindowChrome {
                    decorations: false,
                    backdrop: BackdropMaterial::Acrylic,
                    theme: ThemePreference::Light,
                    border_color: Some(Color::from_rgba8(42, 111, 151, 255)),
                    titlebar_color: Some(Color::from_rgba8(24, 32, 44, 255)),
                    titlebar_text_color: Some(Color::from_rgba8(240, 244, 248, 255)),
                };
                context.set_chrome(view, chrome);
                context.send(RuntimeEvent::Wake);
                self.advance(13);
            }
            13 => {
                let scheme = self
                    .views
                    .get(&view)
                    .expect("main exists")
                    .ui
                    .color_scheme();
                if scheme != ColorScheme::Light {
                    self.wait_redraw(context, view, "runtime chrome scheme update");
                    return;
                }
                if self.stability_frames < 20 {
                    self.stability_frames += 1;
                    context.request_redraw(view);
                    if let Some(secondary) = self.secondary {
                        context.request_redraw(secondary);
                    }
                    return;
                }
                let secondary = self.secondary.expect("the secondary view exists");
                let secondary_frames = self.views.get(&secondary).expect("secondary exists").frames;
                self.check(
                    secondary_frames >= 15,
                    "both windows keep rendering across multiple frames",
                );
                context.close_window(secondary);
                self.advance(14);
                context.request_redraw(view);
            }
            14 => {
                let secondary = self.secondary.expect("the secondary view exists");
                let closed = self
                    .report
                    .lock()
                    .expect("report lock")
                    .closed
                    .contains(&secondary.raw());
                if !closed {
                    self.wait_redraw(context, view, "secondary window closure");
                    return;
                }
                self.check(
                    self.views.contains_key(&view),
                    "the main window remains alive after the secondary closes",
                );
                self.advance(15);
                context.request_redraw(view);
            }
            15 => {
                let Some(status) = self.window_status.clone() else {
                    self.wait_redraw(context, view, "window status");
                    return;
                };
                let (title, icon, scale, viewport) = {
                    let ui = &self.views.get(&view).expect("the main view exists").ui;
                    (
                        ui.window_title(),
                        ui.window_icon().map(|icon| (icon.width(), icon.height())),
                        ui.scale(),
                        ui.viewport(),
                    )
                };
                let (editor_point, source_point, drop_point, cursor_point) = {
                    let ui = &self.views.get(&view).expect("the main view exists").ui;
                    let center = |name: &str| {
                        let node = ui
                            .document()
                            .find(name)
                            .unwrap_or_else(|| panic!("the cursor probe node {name:?} exists"));
                        let rect = *ui
                            .bounds(node)
                            .unwrap_or_else(|| panic!("the cursor probe node {name:?} has bounds"));
                        Point::new(
                            rect.origin.x + rect.size.width * 0.5,
                            rect.origin.y + rect.size.height * 0.5,
                        )
                    };
                    (
                        center("editor"),
                        center("source"),
                        center("drop"),
                        center("cursor_probe"),
                    )
                };
                let (cursors, custom_cursor) = {
                    let slot = self.views.get_mut(&view).expect("the main view exists");
                    let custom = slot.ui.cursor_request_at(cursor_point);
                    let custom = custom.image().map(|image| {
                        (
                            image.name().to_string(),
                            image.data().width(),
                            image.data().height(),
                            image.hotspot_x(),
                            image.hotspot_y(),
                        )
                    });
                    (
                        (
                            slot.ui.cursor_at(editor_point),
                            slot.ui.cursor_at(source_point),
                            slot.ui.cursor_at(drop_point),
                            slot.ui.cursor_at(Point::new(10.0, 10.0)),
                        ),
                        custom,
                    )
                };
                let expected_title = format!("Spes {}", self.count(view));
                self.check(
                    status.title == expected_title,
                    "the window status tracks the bound title",
                );
                self.check(
                    title.as_deref() == Some(expected_title.as_str()),
                    "the document resolves the bound window title",
                );
                self.check(
                    icon == Some((16, 16)) && status.icon == Some((16, 16)),
                    "the window icon comes from the document image resource",
                );
                self.check(
                    (scale - status.scale_factor as f32).abs() <= 0.001
                        && viewport.width > 0.0
                        && viewport.height > 0.0,
                    "the view scale stays synchronized with the window",
                );
                self.check(
                    status.monitor.as_ref().is_some_and(|monitor| {
                        (monitor.scale_factor - status.scale_factor).abs() < 1e-6
                    }),
                    "the window monitor status stays synchronized with the display scale",
                );
                self.check(
                    cursors.0 == CursorStyle::Text,
                    "a text input resolves the text cursor",
                );
                self.check(
                    cursors.1 == CursorStyle::Grab && cursors.3 == CursorStyle::Grab,
                    "an explicit grab cursor applies to configured nodes and their ancestors",
                );
                self.check(
                    cursors.2 == CursorStyle::Copy,
                    "an explicit copy cursor applies to the configured node",
                );
                self.check(
                    custom_cursor == Some(("app-icon".to_string(), 16, 16, 3, 5)),
                    "a node custom cursor resolves its registered image and hotspot",
                );
                self.check_system_events(view);
                self.initial_size = Some((status.inner_size.width, status.inner_size.height));
                self.fullscreen_frames = 0;
                context.set_fullscreen(view, true);
                self.advance(16);
                context.request_redraw(view);
            }
            16 => {
                let Some(status) = self.window_status.clone() else {
                    self.wait_redraw(context, view, "fullscreen window state");
                    return;
                };
                let synchronized = self
                    .views
                    .get(&view)
                    .is_some_and(|slot| viewport_matches_status(&slot.ui, &status));
                if !status.fullscreen || !synchronized {
                    self.wait_redraw(context, view, "fullscreen window state");
                    return;
                }
                self.fullscreen_frames += 1;
                if self.fullscreen_frames < 6 {
                    context.request_redraw(view);
                    return;
                }
                context.set_fullscreen(view, false);
                self.advance(17);
                context.request_redraw(view);
            }
            17 => {
                let Some(status) = self.window_status.clone() else {
                    self.wait_redraw(context, view, "restored window state");
                    return;
                };
                let initial = self
                    .initial_size
                    .expect("the windowed size is captured before fullscreen");
                let restored = (i64::from(status.inner_size.width) - i64::from(initial.0)).abs()
                    <= 8
                    && (i64::from(status.inner_size.height) - i64::from(initial.1)).abs() <= 8;
                let synchronized = self
                    .views
                    .get(&view)
                    .is_some_and(|slot| viewport_matches_status(&slot.ui, &status));
                if status.fullscreen || !restored || !synchronized {
                    self.wait_redraw(context, view, "restored window state");
                    return;
                }
                self.check(
                    status.title == format!("Spes {}", self.count(view)),
                    "the bound title remains synchronized after fullscreen transitions",
                );
                self.advance(18);
                context.request_redraw(view);
            }
            18 => {
                let Some(status) = self.window_status.clone() else {
                    self.wait_redraw(context, view, "window constraint status");
                    return;
                };
                let (width, height) = status_logical_size(&status);
                match self.constraint_stage {
                    0 => {
                        self.constraint_stage = 1;
                        self.attempts = 0;
                        context.resize_window(view, 200, 100);
                        context.request_redraw(view);
                    }
                    1 => {
                        let height_ok = (356.0..=424.0).contains(&height);
                        if (width - 480.0).abs() > 4.0 || !height_ok {
                            self.wait_redraw(context, view, "minimum window size clamp");
                            return;
                        }
                        self.check(
                            (width - 480.0).abs() <= 4.0 && height_ok,
                            "the window clamps programmatic resizes to its minimum size",
                        );
                        self.constraint_stage = 2;
                        self.attempts = 0;
                        context.resize_window(view, 2000, 2000);
                        context.request_redraw(view);
                    }
                    2 => {
                        let height_ok = (720.0..=784.0).contains(&height);
                        if (width - 900.0).abs() > 4.0 || !height_ok {
                            self.wait_redraw(context, view, "maximum window size clamp");
                            return;
                        }
                        self.check(
                            (width - 900.0).abs() <= 4.0 && height_ok,
                            "the window clamps programmatic resizes to its maximum size",
                        );
                        self.constraint_stage = 3;
                        self.attempts = 0;
                        context.resize_window(view, 720, 560);
                        context.request_redraw(view);
                    }
                    _ => {
                        let height_ok = (560.0..=624.0).contains(&height);
                        if (width - 720.0).abs() > 4.0 || !height_ok {
                            self.wait_redraw(context, view, "restored constrained window size");
                            return;
                        }
                        self.check(
                            (width - 720.0).abs() <= 4.0 && height_ok,
                            "the constrained window restores its requested size",
                        );
                        self.advance(19);
                        context.request_redraw(view);
                    }
                }
            }
            19 => {
                let before = self.count(view);
                self.history_before = before;
                let changed = self
                    .views
                    .get_mut(&view)
                    .expect("the main view exists")
                    .ui
                    .invoke_action("increment", None);
                self.check(changed, "the history probe action updates the store");
                if native_app_menu_supported() {
                    context.trigger_menu("app:main/2");
                } else {
                    self.views
                        .get_mut(&view)
                        .expect("the main view exists")
                        .ui
                        .invoke_action("undo", None);
                }
                self.advance(20);
                context.request_redraw(view);
            }
            20 => {
                if self.count(view) != self.history_before {
                    self.wait_redraw(context, view, "undo command action");
                    return;
                }
                self.check(
                    self.count(view) == self.history_before,
                    "the built-in undo action rewinds store history",
                );
                if native_app_menu_supported() {
                    context.trigger_menu("app:main/3");
                } else {
                    self.views
                        .get_mut(&view)
                        .expect("the main view exists")
                        .ui
                        .invoke_action("redo", None);
                }
                self.advance(21);
                context.request_redraw(view);
            }
            21 => {
                if self.count(view) != self.history_before + 1 {
                    self.wait_redraw(context, view, "redo command action");
                    return;
                }
                self.check(
                    self.count(view) == self.history_before + 1,
                    "the built-in undo and redo menu commands rewind and replay store history",
                );
                context.inject_close_request(view);
                self.advance(22);
                context.request_redraw(view);
            }
            22 => {
                if self.views.contains_key(&view) && !self.close_guarded(view) {
                    self.wait_redraw(context, view, "close interception action");
                    return;
                }
                let guarded = self.close_guarded(view);
                let alive = self.views.contains_key(&view);
                self.check(
                    guarded,
                    "the window close request dispatches its close interception action",
                );
                self.check(
                    alive,
                    "the intercepted window remains open after the close request",
                );
                self.advance(23);
                context.close_window(view);
            }
            _ => {}
        }
    }
}

fn tray_icon() -> ImageData {
    let mut rgba = vec![0u8; 16 * 16 * 4];
    for pixel in rgba.as_chunks_mut::<4>().0 {
        *pixel = [64, 148, 196, 255];
    }
    ImageData::new(16, 16, rgba)
}

fn document_constraints() -> WindowConstraints {
    WindowConstraints {
        min_size: Some((480.0, 360.0)),
        max_size: Some((900.0, 720.0)),
        resizable: true,
        always_on_top: false,
        close_action: Some("close_guard".to_string()),
    }
}

fn secondary_constraints() -> WindowConstraints {
    WindowConstraints {
        min_size: Some((360.0, 240.0)),
        max_size: Some((480.0, 360.0)),
        resizable: false,
        always_on_top: true,
        close_action: None,
    }
}

fn secondary_options() -> WindowOptions {
    #[cfg(target_os = "windows")]
    let backdrop = BackdropMaterial::Mica;
    #[cfg(target_os = "macos")]
    let backdrop = BackdropMaterial::Vibrancy;
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let backdrop = BackdropMaterial::None;
    WindowOptions {
        title: SECONDARY_TITLE.to_string(),
        width: 420,
        height: 300,
        chrome: WindowChrome {
            decorations: false,
            backdrop,
            theme: ThemePreference::Light,
            ..WindowChrome::default()
        },
        constraints: secondary_constraints(),
        ..WindowOptions::default()
    }
}

fn status_logical_size(status: &WindowStatus) -> (f32, f32) {
    let scale = status.scale_factor as f32;
    (
        status.inner_size.width as f32 / scale,
        status.inner_size.height as f32 / scale,
    )
}

fn main_options() -> WindowOptions {
    WindowOptions {
        title: MAIN_TITLE.to_string(),
        width: 720,
        height: 560,
        chrome: WindowChrome {
            decorations: false,
            backdrop: BackdropMaterial::None,
            theme: ThemePreference::Dark,
            ..WindowChrome::default()
        },
        ..WindowOptions::default()
    }
}

impl Application for Automation {
    fn open(&mut self, view: ViewId, options: &WindowOptions, context: &mut RuntimeContext) {
        *self.context_slot.lock().expect("context slot lock") = Some(context.clone());
        let viewport = Size::new(options.width as f32, options.height as f32);
        if options.title == SECONDARY_TITLE {
            let ui = Ui::from_toml(SECONDARY_DOCUMENT, viewport);
            self.views.insert(view, ViewSlot { ui, frames: 0 });
            self.secondary = Some(view);
            return;
        }
        let mut ui = Ui::from_toml(MAIN_DOCUMENT, viewport);
        let mut icon_pixels = vec![0u8; 16 * 16 * 4];
        for pixel in icon_pixels.as_chunks_mut::<4>().0 {
            *pixel = [64, 148, 196, 255];
        }
        ui.define_image(
            "app-icon",
            ImageSource::Raster(ImageData::new(16, 16, icon_pixels)),
        );
        let editor = ui.document().find("editor");
        if let Some(editor) = editor {
            ui.set_focus(Some(editor));
        } else {
            self.check(false, "the main document defines the editor node");
        }
        self.views.insert(view, ViewSlot { ui, frames: 0 });
        self.main = Some(view);
        self.advance(0);
    }

    fn ui(&mut self, view: ViewId) -> &mut Ui {
        &mut self.views.get_mut(&view).expect("the view exists").ui
    }

    fn event(&mut self, view: ViewId, event: UiEvent, _context: &mut RuntimeContext) {
        if self.main != Some(view) {
            return;
        }
        match event {
            UiEvent::DragOver {
                target: Some(_),
                effect,
            } if !effect.is_none() => self.drag_over_seen = true,
            UiEvent::Drop {
                target: Some(_),
                effect,
                ..
            } if !effect.is_none() => self.drop_seen = true,
            UiEvent::Action { name, .. } => self.actions_seen.push(name),
            _ => {}
        }
    }

    fn frame(&mut self, view: ViewId, stats: &FrameStats, context: &mut RuntimeContext) {
        if let Some(slot) = self.views.get_mut(&view) {
            slot.frames += 1;
        }
        if self.main == Some(view) {
            self.drive_main(view, stats, context);
        }
    }

    fn frame_outcome(
        &mut self,
        _view: ViewId,
        outcome: FrameOutcome,
        context: &mut RuntimeContext,
    ) {
        self.report
            .lock()
            .expect("report lock")
            .outcomes
            .push(outcome);
        if outcome == FrameOutcome::Skipped
            && let Some(main) = self.main
        {
            context.request_redraw(main);
        }
    }

    fn window_state(&mut self, view: ViewId, status: &WindowStatus, _context: &mut RuntimeContext) {
        if self.main == Some(view) {
            self.window_status = Some(status.clone());
        }
        if self.secondary == Some(view) {
            self.secondary_status = Some(status.clone());
        }
    }

    fn system(&mut self, event: SystemEvent, _context: &mut RuntimeContext) {
        self.system_events.push(event);
    }

    fn clipboard(&mut self, event: ClipboardEvent, context: &mut RuntimeContext) {
        match event {
            ClipboardEvent::Formats { request, formats } => {
                if self.clipboard_formats == Some(request) {
                    for format in [
                        TransferFormats::TEXT,
                        TransferFormats::HTML,
                        TransferFormats::RTF,
                        TransferFormats::IMAGE,
                        TransferFormats::FILES,
                    ] {
                        self.check(
                            formats.contains(format),
                            format!("the clipboard advertises format {format:?}"),
                        );
                    }
                    self.formats_ok = true;
                    if let Some(main) = self.main {
                        context.request_redraw(main);
                    }
                }
            }
            ClipboardEvent::Read { request, data } => {
                if self.clipboard_read != Some(request) {
                    return;
                }
                let mut checks = Vec::new();
                match (self.expected_clipboard.as_ref(), data.as_ref()) {
                    (Some(expected), Some(data)) => {
                        checks.push((
                            data.plain_text() == expected.plain_text(),
                            "the clipboard round-trips plain text",
                        ));
                        checks.push((
                            data.html().is_some_and(|html| html.contains("clip")),
                            "the clipboard round-trips HTML",
                        ));
                        checks.push((data.raw_rtf().is_some(), "the clipboard round-trips RTF"));
                        let image_ok = match (expected.image(), data.image()) {
                            (Some(expected), Some(actual)) => {
                                expected.width() == actual.width()
                                    && expected.height() == actual.height()
                                    && expected.pixels() == actual.pixels()
                            }
                            _ => false,
                        };
                        checks.push((image_ok, "the clipboard round-trips image pixels"));
                        checks.push((
                            data.files() == expected.files(),
                            "the clipboard round-trips file lists",
                        ));
                    }
                    _ => checks.push((false, "the clipboard read returns the written payload")),
                }
                for (condition, message) in checks {
                    self.check(condition, message);
                }
                self.clipboard_ok = true;
                if let Some(main) = self.main {
                    context.request_redraw(main);
                }
            }
            _ => {}
        }
    }

    fn capture(&mut self, view: ViewId, capture: &CapturedFrame, context: &mut RuntimeContext) {
        if self.main != Some(view) {
            return;
        }
        self.report
            .lock()
            .expect("report lock")
            .captures
            .push((capture.width(), capture.height()));
        match self.capture_phase {
            1 => {
                let (preedit, has_editor, scheme) = {
                    let slot = self.views.get(&view).expect("the main view exists");
                    (
                        slot.ui.ime_preedit().map(|(text, _)| text.to_string()),
                        slot.ui.document().find("editor").is_some(),
                        slot.ui.color_scheme(),
                    )
                };
                self.check(has_editor, "the main document defines the editor node");
                self.check(preedit.is_none(), "the baseline frame has no IME preedit");
                self.check(
                    capture.width() > 0 && capture.height() > 0,
                    "the real swapchain frame is captured",
                );
                self.check(
                    scheme == ColorScheme::Dark,
                    "the captured main frame uses the dark scheme",
                );
                self.reference_capture =
                    Some((capture.width(), capture.height(), capture.pixels().to_vec()));
                let event = self
                    .views
                    .get_mut(&view)
                    .expect("the main view exists")
                    .ui
                    .ime(ImeEvent::Preedit {
                        text: "ni".to_string(),
                        cursor: Some((2, 2)),
                    });
                self.check(
                    matches!(event, UiEvent::Ime(ImeEvent::Preedit { .. })),
                    "the editor accepts IME preedit",
                );
                self.check(
                    self.views
                        .get(&view)
                        .expect("the main view exists")
                        .ui
                        .ime_preedit()
                        .is_some_and(|(text, _)| text == "ni"),
                    "the IME preedit becomes active before rendering",
                );
                context.request_capture(view);
                self.capture_phase = 2;
            }
            2 => {
                let previous = self
                    .reference_capture
                    .take()
                    .expect("the baseline frame was captured");
                self.check(
                    previous.0 == capture.width()
                        && previous.1 == capture.height()
                        && previous.2 != capture.pixels(),
                    "IME preedit renders into the presented frame",
                );
                self.reference_capture =
                    Some((capture.width(), capture.height(), capture.pixels().to_vec()));
                let event = self
                    .views
                    .get_mut(&view)
                    .expect("the main view exists")
                    .ui
                    .ime(ImeEvent::Commit("你好".to_string()));
                self.check(
                    matches!(event, UiEvent::Ime(ImeEvent::Commit(_))),
                    "the IME commit reaches the editor",
                );
                let text = self
                    .views
                    .get(&view)
                    .expect("the main view exists")
                    .ui
                    .store()
                    .expect(&Path::parse("note"))
                    .as_document()
                    .plain_text();
                self.check(
                    text.contains("你好"),
                    "the IME commit updates the bound rich document",
                );
                context.request_capture(view);
                self.capture_phase = 3;
            }
            3 => {
                let previous = self
                    .reference_capture
                    .take()
                    .expect("the preedit frame was captured");
                self.check(
                    previous.0 == capture.width()
                        && previous.1 == capture.height()
                        && previous.2 != capture.pixels(),
                    "the committed IME text renders into the presented frame",
                );
                self.capture_phase = 0;
                self.run_content_checks(view, context);
                self.advance(3);
                context.request_redraw(view);
            }
            _ => {}
        }
    }

    fn close(&mut self, view: ViewId, _context: &mut RuntimeContext) {
        self.report
            .lock()
            .expect("report lock")
            .closed
            .push(view.raw());
        if self.main == Some(view) {
            self.report.lock().expect("report lock").completed = true;
        }
        self.views.remove(&view);
    }
}

impl Automation {
    fn run_content_checks(&mut self, view: ViewId, context: &mut RuntimeContext) {
        let (badge_hit, badge) = {
            let slot = self.views.get_mut(&view).expect("the main view exists");
            let viewport = slot.ui.viewport();
            let badge = slot
                .ui
                .document()
                .find("overlay_badge")
                .expect("the overlay badge exists");
            let hit = slot
                .ui
                .hit_test(Point::new(viewport.width - 12.0, viewport.height - 12.0));
            (hit, badge)
        };
        self.check(
            badge_hit == Some(badge),
            "the fixed z-index overlay badge sits above the real window viewport",
        );
        let timer_count = self
            .views
            .get(&view)
            .expect("the main view exists")
            .ui
            .store()
            .expect(&Path::parse("timer_count"))
            .as_int();
        self.check(
            timer_count >= 1,
            "a declarative timer fires through the real runtime event loop",
        );
        self.run_modern_style_checks(view);
        self.run_modern_css_checks(view);
        self.run_css_foundations_checks(view);
        self.check(
            self.actions_seen.iter().any(|name| name == "timer_tick"),
            "timer actions dispatch UiEvent::Action to the application",
        );
        self.check_query_variants(view);
        self.run_evolution_checks(view);
        self.run_accessibility_checks(view);
        self.run_rich_checks(view);
        self.run_drag_checks(view, context);
        self.run_system_checks(view, context);
        self.run_view_transition_check(view);
        if self.clipboard_available {
            self.start_clipboard_round_trip(view, context);
        }
        if native_app_menu_supported() {
            context.trigger_menu("app:main/0");
        }
    }

    fn run_system_checks(&mut self, view: ViewId, context: &RuntimeContext) {
        self.system_sent.push(context.inject_file_dialog(
            view,
            FileDialogResult::Selected(vec![self.file_path.clone()]),
        ));
        self.system_sent
            .push(context.inject_file_dialog(view, FileDialogResult::Cancelled));
        self.system_sent
            .push(context.inject_message_dialog(view, MessageDialogResult::Yes));
        self.system_sent.push(context.inject_open_url(view, Ok(())));
        self.system_sent
            .push(context.inject_reveal_path(view, Ok(())));
        self.system_sent.push(context.inject_notification(
            view,
            NotificationResult::Activated {
                action: Some("open".to_string()),
            },
        ));
        self.system_sent.push(context.inject_taskbar(
            view,
            TaskbarOperation::Progress(TaskbarProgress::Normal(0.5)),
            TaskbarResult::Applied,
        ));
        context.request_attention(view, AttentionRequest::Informational);
        context.request_attention(view, AttentionRequest::None);
    }

    fn run_modern_style_checks(&mut self, view: ViewId) {
        let (
            layout_ok,
            header_ok,
            main_ok,
            scheme_ok,
            hdr_ok,
            missing_ok,
            subgrid_ok,
            field_sizing_ok,
            discrete_ok,
        ) = {
            let slot = self.views.get_mut(&view).expect("the main view exists");
            let name = |ui: &Ui, name: &str| {
                ui.document()
                    .find(name)
                    .unwrap_or_else(|| panic!("the modern style node {name:?} exists"))
            };
            let header = slot.ui.rect(name(&slot.ui, "grid_header")).copied();
            let sidebar = slot.ui.rect(name(&slot.ui, "grid_sidebar")).copied();
            let main = slot.ui.rect(name(&slot.ui, "grid_main")).copied();
            let header_color = slot
                .ui
                .resolved(name(&slot.ui, "grid_header"))
                .and_then(|resolved| resolved.style.background.solid_color());
            let main_color = slot
                .ui
                .resolved(name(&slot.ui, "grid_main"))
                .and_then(|resolved| resolved.style.background.solid_color());
            let layout_ok = header == Some(spes_geometry::Rect::new(300.0, 64.0, 200.0, 20.0))
                && sidebar == Some(spes_geometry::Rect::new(300.0, 84.0, 60.0, 40.0))
                && main == Some(spes_geometry::Rect::new(360.0, 84.0, 140.0, 40.0));
            let original_scheme = slot.ui.color_scheme();
            let swatch = name(&slot.ui, "scheme_swatch");
            slot.ui.set_color_scheme(ColorScheme::Light);
            let light_color = slot
                .ui
                .resolved(swatch)
                .and_then(|resolved| resolved.style.background.solid_color());
            slot.ui.set_color_scheme(ColorScheme::Dark);
            let dark_color = slot
                .ui
                .resolved(swatch)
                .and_then(|resolved| resolved.style.background.solid_color());
            slot.ui.set_color_scheme(original_scheme);
            let scheme_ok = light_color == Some(Color::parse("#ff0000"))
                && dark_color == Some(Color::parse("#0000ff"));
            let hdr_color = slot
                .ui
                .resolved(name(&slot.ui, "hdr_swatch"))
                .and_then(|resolved| resolved.style.background.solid_color());
            let hdr_ok = hdr_color.is_some_and(|color| {
                (color.r - 1.0).abs() < 0.01
                    && (color.g - 1.0).abs() < 0.01
                    && (color.b - 1.0).abs() < 0.01
            });
            let missing_color = slot
                .ui
                .resolved(name(&slot.ui, "missing_swatch"))
                .and_then(|resolved| resolved.style.background.solid_color());
            let missing_ok = missing_color
                .is_some_and(|color| color.r > 0.99 && color.g > 0.99 && color.b < 0.01);
            let subgrid_rect = slot.ui.rect(name(&slot.ui, "subgrid_b")).copied();
            let subgrid_ok =
                subgrid_rect == Some(spes_geometry::Rect::new(568.0, 120.0, 112.0, 20.0));
            let field = name(&slot.ui, "field_probe");
            let initial_field = slot.ui.rect(field).copied();
            slot.ui.store_mut().set(
                &Path::parse("field_text"),
                Value::Text("A much longer field".into()),
            );
            slot.ui.update();
            let grown_field = slot.ui.rect(field).copied();
            let field_sizing_ok = initial_field.is_some_and(|rect| rect.size.width > 0.0)
                && grown_field.is_some_and(|rect| {
                    initial_field.is_some_and(|initial| rect.size.width > initial.size.width + 20.0)
                });
            slot.ui
                .store_mut()
                .set(&Path::parse("field_text"), Value::Text("Hi".into()));
            slot.ui.update();

            slot.ui.advance(0.2);
            let panel = name(&slot.ui, "entry_panel");
            let settled = slot.ui.resolved(panel).is_some_and(|resolved| {
                resolved.visible
                    && (resolved.style.opacity - 1.0).abs() < 1e-3
                    && resolved.style.translate_y.abs() < 1e-3
            });
            slot.ui
                .store_mut()
                .set(&Path::parse("panel_open"), Value::Bool(false));
            slot.ui
                .store_mut()
                .set(&Path::parse("panel_opacity"), Value::Float(0.0));
            slot.ui.update();
            let exiting_visible = slot
                .ui
                .resolved(panel)
                .is_some_and(|resolved| resolved.visible);
            slot.ui.advance(0.05);
            let mid_exit = slot.ui.resolved(panel).is_some_and(|resolved| {
                resolved.visible && resolved.style.opacity > 0.35 && resolved.style.opacity < 0.65
            });
            slot.ui.advance(0.06);
            let hidden = slot
                .ui
                .resolved(panel)
                .is_some_and(|resolved| !resolved.visible);
            slot.ui
                .store_mut()
                .set(&Path::parse("panel_open"), Value::Bool(true));
            slot.ui
                .store_mut()
                .set(&Path::parse("panel_opacity"), Value::Float(1.0));
            slot.ui.update();
            let entering = slot.ui.resolved(panel).is_some_and(|resolved| {
                resolved.visible && resolved.style.opacity < 0.2 && resolved.style.translate_y > 6.0
            });
            slot.ui.advance(0.05);
            let mid_entry = slot.ui.resolved(panel).is_some_and(|resolved| {
                resolved.visible && resolved.style.opacity > 0.35 && resolved.style.opacity < 0.65
            });
            slot.ui.advance(0.06);
            let entered = slot.ui.resolved(panel).is_some_and(|resolved| {
                resolved.visible
                    && (resolved.style.opacity - 1.0).abs() < 1e-3
                    && resolved.style.translate_y.abs() < 1e-3
            });
            (
                layout_ok,
                header_color == Some(Color::parse("oklch(70% 0.15 180)")),
                main_color == Some(Color::parse("color-mix(in srgb, #ff0000, #0000ff)")),
                scheme_ok,
                hdr_ok,
                missing_ok,
                subgrid_ok,
                field_sizing_ok,
                settled
                    && exiting_visible
                    && mid_exit
                    && hidden
                    && entering
                    && mid_entry
                    && entered,
            )
        };
        self.check(
            layout_ok,
            "grid template areas place named items in the live window layout",
        );
        self.check(
            header_ok,
            "the live window resolves CSS Color 4 values in node styles",
        );
        self.check(
            main_ok,
            "the live window resolves color-mix values in node styles",
        );
        self.check(
            scheme_ok,
            "the live window resolves light-dark colors against the active color scheme",
        );
        self.check(
            hdr_ok,
            "the live window resolves rec2100 HDR colors in node styles",
        );
        self.check(
            missing_ok,
            "the live window resolves color-mix missing components in node styles",
        );
        self.check(
            subgrid_ok,
            "the live window shares parent grid tracks with a subgrid item",
        );
        self.check(
            field_sizing_ok,
            "the live window sizes a field-sizing content input to its value",
        );
        self.check(
            discrete_ok,
            "the live window animates entry and exit with allow_discrete transitions",
        );
    }

    fn run_view_transition_check(&mut self, view: ViewId) {
        let (started, active, progress_ok, deferred_ok, merged_ok, moved_ok) = {
            let slot = self.views.get_mut(&view).expect("the main view exists");
            let card = slot
                .ui
                .document()
                .find("view_card")
                .expect("the view transition card exists");
            let before = slot.ui.scene().instances().len();
            let x0 = slot.ui.rect(card).map(|rect| rect.origin.x);
            let started = slot.ui.start_view_transition();
            slot.ui
                .store_mut()
                .set(&Path::parse("card_left"), Value::Int(600));
            slot.ui.update();
            let active = slot.ui.view_transition_active();
            let deferred_ok = x0 == Some(520.0)
                && slot
                    .ui
                    .rect(card)
                    .is_some_and(|rect| (rect.origin.x - 520.0).abs() < 0.01);
            slot.ui.advance(0.1);
            let progress = slot.ui.view_transition_progress();
            let progress_ok = progress.is_some_and(|progress| (progress - 0.125).abs() < 0.03);
            let merged_ok = slot.ui.scene().instances().len() > before;
            let moved_ok = slot
                .ui
                .rect(card)
                .is_some_and(|rect| (rect.origin.x - 530.0).abs() < 2.0);
            (
                started,
                active,
                progress_ok,
                deferred_ok,
                merged_ok,
                moved_ok,
            )
        };
        self.check(
            started,
            "a view transition captures the current rendered snapshot",
        );
        self.check(
            active,
            "the next update activates the pending view transition",
        );
        self.check(
            deferred_ok,
            "a named view transition item starts from its previous position",
        );
        self.check(
            progress_ok,
            "the view transition advances with the animation clock",
        );
        self.check(
            merged_ok,
            "the view transition composites old and new rendered scenes",
        );
        self.check(
            moved_ok,
            "a named view transition item morphs toward its new layout position",
        );
    }

    fn run_modern_css_checks(&mut self, view: ViewId) {
        let (repeat_ok, gradient_ok, contrast_ok, wrap_ok, scroll_state_ok, anchor_ok) = {
            let slot = self.views.get_mut(&view).expect("the main view exists");
            let rect = |ui: &Ui, name: &str| ui.rect(name_of(ui, name)).copied();
            fn name_of(ui: &Ui, name: &str) -> spes_document::NodeId {
                ui.document()
                    .find(name)
                    .unwrap_or_else(|| panic!("the modern CSS node {name:?} exists"))
            }
            let repeat_ok = rect(&slot.ui, "repeat_a")
                == Some(spes_geometry::Rect::new(300.0, 270.0, 70.0, 20.0))
                && rect(&slot.ui, "repeat_b")
                    == Some(spes_geometry::Rect::new(370.0, 270.0, 70.0, 20.0))
                && rect(&slot.ui, "repeat_c")
                    == Some(spes_geometry::Rect::new(440.0, 270.0, 70.0, 20.0));
            let gradient_ok = slot
                .ui
                .scene()
                .gradients()
                .iter()
                .any(|gradient| gradient.repeating == 1);
            let contrast = name_of(&slot.ui, "contrast_probe");
            let original_scheme = slot.ui.color_scheme();
            slot.ui.set_color_scheme(ColorScheme::Light);
            let light = slot
                .ui
                .resolved(contrast)
                .map(|resolved| resolved.style.text.color);
            slot.ui.set_color_scheme(ColorScheme::Dark);
            let dark = slot
                .ui
                .resolved(contrast)
                .map(|resolved| resolved.style.text.color);
            slot.ui.set_color_scheme(original_scheme);
            let contrast_ok = light == Some(Color::BLACK) && dark == Some(Color::WHITE);
            let balance = name_of(&slot.ui, "balance_probe");
            let wrap_ok = slot.ui.resolved(balance).is_some_and(|resolved| {
                resolved.style.text.wrap == spes_document::TextWrap::Balance
            });
            let scroll = name_of(&slot.ui, "auto_scroll");
            let header = name_of(&slot.ui, "auto_header");
            let header_color = |ui: &Ui| {
                ui.resolved(header)
                    .and_then(|resolved| resolved.style.background.solid_color())
            };
            let initial = header_color(&slot.ui) == Some(Color::from_hex("#ff0000"));
            let moved = slot.ui.scroll_to(scroll, Point::new(0.0, 40.0));
            let stuck = header_color(&slot.ui) == Some(Color::from_hex("#00ff00"));
            slot.ui.scroll_to(scroll, Point::ZERO);
            let reset = header_color(&slot.ui) == Some(Color::from_hex("#ff0000"));
            let anchor = name_of(&slot.ui, "anchor_target");
            let shape_math = name_of(&slot.ui, "shape_math_probe");
            let shape_path = slot
                .ui
                .resolved(shape_math)
                .and_then(|resolved| {
                    let rect = *slot.ui.rect(shape_math)?;
                    resolved.style.resolved_clip_path(rect)
                })
                .map(|path| path.bounds());
            let anchor_ok = rect(&slot.ui, "anchor_target")
                == Some(spes_geometry::Rect::new(520.0, 254.0, 80.0, 20.0))
                && rect(&slot.ui, "area_target")
                    == Some(spes_geometry::Rect::new(520.0, 204.0, 80.0, 20.0))
                && slot.ui.resolved(anchor).is_some_and(|resolved| {
                    resolved.style.text.transform.uppercase()
                        && resolved.style.text.transform.full_width()
                        && resolved.style.text.indent.amount.components() == (4.0, 0.0)
                        && resolved.style.text.overflow_wrap
                            == spes_document::OverflowWrap::Anywhere
                        && resolved.style.text.word_break == spes_document::WordBreak::Normal
                        && resolved.style.text.line_break == spes_document::LineBreak::Loose
                        && resolved.style.corner_shape.top_left.value() == 0.0
                        && resolved.style.clip_path.is_some()
                })
                && shape_path.is_some_and(|bounds| {
                    (bounds.origin.x - 20.0).abs() < 0.1
                        && (bounds.right() - 90.0).abs() < 0.1
                        && bounds.origin.y < -1.0
                });
            (
                repeat_ok,
                gradient_ok,
                contrast_ok,
                wrap_ok,
                initial && moved && stuck && reset,
                anchor_ok,
            )
        };
        self.check(
            repeat_ok,
            "grid repeat distributes a fixed number of live window tracks",
        );
        self.check(
            gradient_ok,
            "a repeating gradient reaches the live window scene",
        );
        self.check(contrast_ok, "contrast-color follows the live color scheme");
        self.check(wrap_ok, "the live window resolves balanced text wrapping");
        self.check(
            scroll_state_ok,
            "a sticky scroll-state container query reacts to live scrolling",
        );
        self.check(
            anchor_ok,
            "anchor functions, corner shapes, clip shapes and text transforms apply in the live window",
        );
    }

    fn run_css_foundations_checks(&mut self, view: ViewId) {
        let (
            variables_ok,
            theme_link_ok,
            visibility_ok,
            pointer_events_ok,
            order_ok,
            preference_ok,
        ) = {
            let slot = self.views.get_mut(&view).expect("the main view exists");
            let ui = &mut slot.ui;
            let node = |ui: &Ui, name: &str| {
                ui.document()
                    .find(name)
                    .unwrap_or_else(|| panic!("the CSS foundation node {name:?} exists"))
            };
            let probe = node(ui, "css_vars_probe");
            let child = node(ui, "css_vars_child");
            let probe_style = ui.resolved(probe).unwrap().style.clone();
            let variables_ok = probe_style.background.solid_color()
                == Some(Color::from_hex("#aa3311"))
                && (probe_style.padding.left - 6.0).abs() < 0.01
                && probe_style.border_color.top == Color::from_hex("#00ff00");
            ui.store_mut().set(
                &Path::parse("theme.css_tone"),
                Value::Text("#ff8800".into()),
            );
            ui.update();
            let child_style = ui.resolved(child).unwrap().style.clone();
            let probe_style = ui.resolved(probe).unwrap().style.clone();
            let theme_link_ok = probe_style.border_color.top == Color::from_hex("#ff8800")
                && child_style.text.color == Color::from_hex("#ff8800")
                && (child_style.text.size - 15.0).abs() < 0.01;
            ui.store_mut().set(
                &Path::parse("theme.css_tone"),
                Value::Text("#00ff00".into()),
            );
            ui.update();

            let parent = node(ui, "css_text_parent");
            let visible_child = node(ui, "css_text_child");
            let parent_rect = *ui.rect(parent).unwrap();
            let child_rect = *ui.rect(visible_child).unwrap();
            let hidden_hit = ui.hit_test(Point::new(
                parent_rect.origin.x + parent_rect.size.width - 4.0,
                parent_rect.origin.y + parent_rect.size.height - 4.0,
            ));
            let child_hit = ui.hit_test(Point::new(
                child_rect.origin.x + child_rect.size.width * 0.5,
                child_rect.origin.y + child_rect.size.height * 0.5,
            ));
            let inherited_visibility_ok = {
                let parent_resolved = ui.resolved(parent).unwrap();
                let child_resolved = ui.resolved(visible_child).unwrap();
                !parent_resolved.is_shown()
                    && parent_resolved.is_rendered()
                    && child_resolved.is_shown()
                    && (child_resolved.style.text.size - 20.0).abs() < 0.01
                    && child_resolved.style.text.weight == 700
                    && child_resolved.style.text.color == Color::from_hex("#abcdef")
            };
            let visibility_ok =
                inherited_visibility_ok && hidden_hit.is_none() && child_hit == Some(visible_child);

            let barrier = node(ui, "css_pe_barrier");
            let inside = node(ui, "css_pe_inside");
            let barrier_rect = *ui.rect(barrier).unwrap();
            let barrier_only = Point::new(
                barrier_rect.origin.x + barrier_rect.size.width - 4.0,
                barrier_rect.origin.y + barrier_rect.size.height * 0.5,
            );
            let inside_point =
                Point::new(barrier_rect.origin.x + 10.0, barrier_rect.origin.y + 10.0);
            let pointer_style_ok = {
                let barrier_pointer = ui.resolved(barrier).is_some_and(|resolved| {
                    resolved.style.pointer_events == spes_document::PointerEvents::None
                });
                let inside_pointer = ui.resolved(inside).is_some_and(|resolved| {
                    resolved.style.pointer_events == spes_document::PointerEvents::Auto
                });
                barrier_pointer && inside_pointer
            };
            let pointer_events_ok = pointer_style_ok
                && ui.hit_test(barrier_only).is_none()
                && ui.hit_test(inside_point) == Some(inside);

            let row = node(ui, "css_order_row");
            let order_a = node(ui, "css_order_a");
            let order_b = node(ui, "css_order_b");
            let row_rect = *ui.rect(row).unwrap();
            let a_rect = *ui.rect(order_a).unwrap();
            let b_rect = *ui.rect(order_b).unwrap();
            let order_ok = (b_rect.origin.x - row_rect.origin.x).abs() < 0.5
                && (a_rect.origin.x - (row_rect.origin.x + 60.0)).abs() < 0.5;

            let pref = node(ui, "css_pref_probe");
            let original_scheme = ui.color_scheme();
            ui.set_color_scheme(ColorScheme::Dark);
            let dark_bg = ui
                .resolved(pref)
                .and_then(|resolved| resolved.style.background.solid_color());
            ui.set_color_scheme(ColorScheme::Light);
            let light_bg = ui
                .resolved(pref)
                .and_then(|resolved| resolved.style.background.solid_color());
            ui.set_color_scheme(original_scheme);
            let pref_width = ui.rect(pref).map(|rect| rect.size.width);
            let preference_ok = dark_bg == Some(Color::from_hex("#222222"))
                && light_bg == Some(Color::from_hex("#111111"))
                && pref_width == Some(48.0);
            (
                variables_ok,
                theme_link_ok,
                visibility_ok,
                pointer_events_ok,
                order_ok,
                preference_ok,
            )
        };
        self.check(
            variables_ok,
            "CSS custom properties resolve in live node styles",
        );
        self.check(
            theme_link_ok,
            "a custom property referencing a theme token updates styles and inherited text",
        );
        self.check(
            visibility_ok,
            "visibility inherits and hides paint and pointer targeting while shown children remain",
        );
        self.check(
            pointer_events_ok,
            "pointer-events none passes pointer targeting through to auto descendants",
        );
        self.check(
            order_ok,
            "order reorders flex layout children in the live window",
        );
        self.check(
            preference_ok,
            "orientation, aspect ratio and color-scheme media queries update variants in the live window",
        );
    }

    fn check_query_variants(&mut self, view: ViewId) {
        let (viewport, viewport_background, card_width, child_background) = {
            let slot = self.views.get(&view).expect("the main view exists");
            let viewport = slot.ui.viewport();
            let viewport_box = slot
                .ui
                .document()
                .find("responsive_box")
                .expect("the viewport query node exists");
            let query_card = slot
                .ui
                .document()
                .find("query_card")
                .expect("the query container exists");
            let query_child = slot
                .ui
                .document()
                .find("query_child")
                .expect("the query child exists");
            (
                viewport,
                slot.ui
                    .resolved(viewport_box)
                    .unwrap()
                    .style
                    .background
                    .clone(),
                slot.ui.rect(query_card).unwrap().size.width,
                slot.ui
                    .resolved(query_child)
                    .unwrap()
                    .style
                    .background
                    .clone(),
            )
        };
        let is_green = |background: &spes_document::Background| {
            background.solid_color() == Some(Color::from_hex("#00ff00"))
        };
        self.check(
            is_green(&viewport_background) == (viewport.width <= 680.0),
            "the viewport size query matches the live window width",
        );
        self.check(
            is_green(&child_background) == (card_width <= 400.0),
            "the container size query matches the live container width",
        );
    }

    fn run_evolution_checks(&mut self, view: ViewId) {
        let (limit_ok, initial_ok, middle_ok, end_ok, idle_ok, paste_ok, enter_ok, deletion_ok) = {
            let slot = self.views.get_mut(&view).expect("the main view exists");
            let scroll = slot
                .ui
                .document()
                .find("timeline_scroll")
                .expect("the timeline scroll container exists");
            let indicator = slot
                .ui
                .document()
                .find("timeline_indicator")
                .expect("the scroll timeline indicator exists");
            let target = slot
                .ui
                .document()
                .find("timeline_target")
                .expect("the view timeline target exists");
            let limit = slot
                .ui
                .scroll_limit(scroll)
                .expect("the timeline scroll range exists");
            let limit_ok = (limit.height - 120.0).abs() <= 1.0;
            let initial_ok = slot.ui.resolved(indicator).unwrap().style.opacity == 0.0
                && slot.ui.resolved(target).unwrap().style.translate_x == 0.0;
            let generation = slot.ui.generation();
            let moved_mid = slot
                .ui
                .scroll_to(scroll, Point::new(0.0, limit.height * 0.5));
            let middle_opacity = slot.ui.resolved(indicator).unwrap().style.opacity;
            let middle_translate = slot.ui.resolved(target).unwrap().style.translate_x;
            let middle_ok = moved_mid
                && slot.ui.generation() > generation
                && (middle_opacity - 0.5).abs() < 1e-3
                && (middle_translate - 24.0).abs() < 0.1;
            let moved_end = slot.ui.scroll_to(scroll, Point::new(0.0, limit.height));
            let end_opacity = slot.ui.resolved(indicator).unwrap().style.opacity;
            let end_translate = slot.ui.resolved(target).unwrap().style.translate_x;
            let end_ok = moved_end && end_opacity == 1.0 && (end_translate - 40.0).abs() < 1e-3;
            let idle_ok = !slot.ui.is_animating();
            slot.ui.scroll_to(scroll, Point::new(0.0, 0.0));
            let draft = slot
                .ui
                .document()
                .find("draft")
                .expect("the draft field exists");
            slot.ui.set_focus(Some(draft));
            let _ = slot.ui.select_all();
            let pasted = slot.ui.paste_text("A\r\nB");
            let pasted_text = slot
                .ui
                .store()
                .expect(&Path::parse("draft"))
                .as_text()
                .to_string();
            let paste_ok = pasted && pasted_text == "A B";
            slot.ui.key(KeyInput::new(
                Key::Named(NamedKey::Enter),
                KeyState::Pressed,
            ));
            slot.ui.key(KeyInput::new(
                Key::Named(NamedKey::Enter),
                KeyState::Released,
            ));
            let after_enter = slot
                .ui
                .store()
                .expect(&Path::parse("draft"))
                .as_text()
                .to_string();
            let enter_ok = after_enter == "A B";
            let command_backspace =
                KeyInput::new(Key::Named(NamedKey::Backspace), KeyState::Pressed).with_modifiers(
                    Modifiers {
                        super_key: true,
                        ..Modifiers::default()
                    },
                );
            slot.ui.key(command_backspace);
            let after_delete = slot
                .ui
                .store()
                .expect(&Path::parse("draft"))
                .as_text()
                .to_string();
            let deletion_ok = after_delete == "A ";
            let editor = slot
                .ui
                .document()
                .find("editor")
                .expect("the editor exists");
            slot.ui.set_focus(Some(editor));
            (
                limit_ok,
                initial_ok,
                middle_ok,
                end_ok,
                idle_ok,
                paste_ok,
                enter_ok,
                deletion_ok,
            )
        };
        self.check(
            limit_ok,
            "the timeline scroll container has its expected range",
        );
        self.check(
            initial_ok,
            "the scroll and view timeline animations start at zero progress",
        );
        self.check(
            middle_ok,
            "scrolling updates scroll-driven and view-driven animations",
        );
        self.check(
            end_ok,
            "the scroll and view timelines reach their end values at the scroll limit",
        );
        self.check(
            idle_ok,
            "timeline-driven animations do not schedule continuous frames",
        );
        self.check(paste_ok, "a single-line input sanitizes pasted line breaks");
        self.check(enter_ok, "a single-line input ignores the enter key");
        self.check(
            deletion_ok,
            "the command backspace removes the previous word",
        );
    }

    fn run_accessibility_checks(&mut self, view: ViewId) {
        let (heading_ok, link_ok, table_ok) = {
            let slot = self.views.get_mut(&view).expect("the main view exists");
            let semantics = slot.ui.semantics();
            let heading_ok = semantics
                .nodes
                .iter()
                .find(|node| node.role == spes_document::Role::Heading)
                .and_then(|node| node.level)
                == Some(1);
            let link_ok = semantics
                .nodes
                .iter()
                .find(|node| node.role == spes_document::Role::Link)
                .and_then(|node| node.description.as_deref())
                == Some("https://spes.dev");
            let table_ok = semantics
                .nodes
                .iter()
                .find(|node| node.role == spes_document::Role::Table)
                .is_some_and(|node| node.row_count == Some(2) && node.column_count == Some(2));
            (heading_ok, link_ok, table_ok)
        };
        self.check(
            heading_ok,
            "the accessibility semantics expose the rich heading level",
        );
        self.check(
            link_ok,
            "the accessibility semantics expose the rich link target",
        );
        self.check(
            table_ok,
            "the accessibility semantics expose the rich table dimensions",
        );
    }

    fn run_rich_checks(&mut self, view: ViewId) {
        let (
            action_ok,
            inserted,
            columns_after_insert,
            undone,
            columns_after_undo,
            toggled,
            headers_after_toggle,
            toggle_undone,
            headers_after_undo,
        ) = {
            let slot = self.views.get_mut(&view).expect("the main view exists");
            let editor = slot
                .ui
                .document()
                .find("editor")
                .expect("the main document defines the editor node");
            let action_ok = slot.ui.window_action_at(Point::new(10.0, 10.0))
                == spes_document::WindowAction::Drag;
            let semantics = slot.ui.semantics();
            let editor_id = SemanticId::Node(editor);
            let value = semantics
                .nodes
                .iter()
                .find(|node| node.id == editor_id)
                .and_then(|node| node.value.clone())
                .expect("the rich editor exposes its canonical text");
            let offset = value
                .chars()
                .position(|character| character == 'C')
                .expect("the table cell C is in the text");
            slot.ui.semantic_action(
                editor,
                SemanticAction::SetTextSelection {
                    anchor: offset,
                    focus: offset,
                },
            );
            let inserted = slot
                .ui
                .rich_command(editor, RichCommand::InsertTableColumnAfter);
            let columns_after_insert =
                table_columns(slot.ui.store().expect(&Path::parse("note")).as_document());
            let undone = slot.ui.rich_command(editor, RichCommand::Undo);
            let columns_after_undo =
                table_columns(slot.ui.store().expect(&Path::parse("note")).as_document());
            let toggled = slot
                .ui
                .rich_command(editor, RichCommand::ToggleTableHeaderRow);
            let headers_after_toggle =
                table_headers(slot.ui.store().expect(&Path::parse("note")).as_document());
            let toggle_undone = slot.ui.rich_command(editor, RichCommand::Undo);
            let headers_after_undo =
                table_headers(slot.ui.store().expect(&Path::parse("note")).as_document());
            (
                action_ok,
                inserted,
                columns_after_insert,
                undone,
                columns_after_undo,
                toggled,
                headers_after_toggle,
                toggle_undone,
                headers_after_undo,
            )
        };
        self.check(
            action_ok,
            "the custom title bar routes its drag window action",
        );
        self.check(
            inserted,
            "the rich table inserts a column after the focused cell",
        );
        self.check(
            columns_after_insert == 3,
            "the table column insertion updates the bound document",
        );
        self.check(undone, "the rich table undoes the column insertion");
        self.check(
            columns_after_undo == 2,
            "the undo restores the table columns",
        );
        self.check(toggled, "the rich table toggles the header row");
        self.check(
            headers_after_toggle.iter().all(|header| !header),
            "the table header toggle updates the bound document",
        );
        self.check(toggle_undone, "the rich table undoes the header toggle");
        self.check(
            headers_after_undo.iter().all(|header| *header),
            "the undo restores the header row",
        );
    }

    fn run_drag_checks(&mut self, view: ViewId, context: &mut RuntimeContext) {
        let (drop_center, scale, drag_source) = {
            let slot = self.views.get_mut(&view).expect("the main view exists");
            let drop = slot
                .ui
                .document()
                .find("drop")
                .expect("the drop target node exists");
            let rect = *slot.ui.bounds(drop).expect("the drop target has bounds");
            let center = Point::new(
                rect.origin.x + rect.size.width * 0.5,
                rect.origin.y + rect.size.height * 0.5,
            );
            let source_rect = slot
                .ui
                .bounds(
                    slot.ui
                        .document()
                        .find("source")
                        .expect("the drag source node exists"),
                )
                .copied()
                .expect("the drag source has bounds");
            let source_point = Point::new(
                source_rect.origin.x + source_rect.size.width * 0.5,
                source_rect.origin.y + source_rect.size.height * 0.5,
            );
            let source = slot.ui.drag_source_at(source_point);
            (center, slot.ui.scale(), source)
        };
        self.check(
            drag_source.is_some_and(|(_, data)| {
                data.raw_text() == Some("source text") && data.raw_html().is_some()
            }),
            "the drag source resolves its declared transfer payload",
        );
        let x = (drop_center.x * scale).round() as i32;
        let y = (drop_center.y * scale).round() as i32;
        let payload = TransferData::from_parts(
            Some("drop text".to_string()),
            Some("<b>drop</b>".to_string()),
            None,
            None,
            Vec::new(),
            None,
        )
        .expect("the drop payload is non-empty");
        context.send(RuntimeEvent::Drag(DragEvent::Enter {
            view,
            data: payload.clone(),
            x,
            y,
            allowed: DropEffect::COPY,
        }));
        context.send(RuntimeEvent::Drag(DragEvent::Drop {
            view,
            data: payload,
            x,
            y,
            allowed: DropEffect::COPY,
            effect: DropEffect::COPY,
        }));
    }

    fn start_clipboard_round_trip(&mut self, _view: ViewId, context: &mut RuntimeContext) {
        let image = TransferImage::from_rgba(
            2,
            2,
            vec![
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255,
            ],
        );
        let data = TransferData::from_parts(
            Some("clipboard text".to_string()),
            Some("<b>clipboard</b>".to_string()),
            Some("**clipboard**".to_string()),
            None,
            vec![self.file_path.clone()],
            Some(image),
        )
        .expect("the clipboard payload is non-empty");
        self.expected_clipboard = Some(data.clone());
        context
            .clipboard()
            .write(data)
            .expect("the clipboard accepts the payload");
        self.clipboard_formats = Some(context.clipboard().query_formats());
        self.clipboard_read = Some(context.clipboard().read_all());
    }
}

fn viewport_matches_status(ui: &Ui, status: &WindowStatus) -> bool {
    if status.scale_factor <= 0.0 || status.inner_size.width == 0 || status.inner_size.height == 0 {
        return false;
    }
    let scale = ui.scale();
    let viewport = ui.viewport();
    let expected_width = status.inner_size.width as f32 / status.scale_factor as f32;
    let expected_height = status.inner_size.height as f32 / status.scale_factor as f32;
    (scale - status.scale_factor as f32).abs() <= 0.001
        && (viewport.width - expected_width).abs() <= 1.0
        && (viewport.height - expected_height).abs() <= 1.0
}

fn table_columns(document: &spes_data::RichDocument) -> usize {
    let spes_data::RichBlock::Table(table) = &document
        .blocks
        .iter()
        .find(|block| matches!(block, spes_data::RichBlock::Table(_)))
        .expect("the rich document contains a table")
    else {
        panic!("the table block exists");
    };
    table.rows.first().map_or(0, |row| row.cells.len())
}

fn table_headers(document: &spes_data::RichDocument) -> Vec<bool> {
    let spes_data::RichBlock::Table(table) = &document
        .blocks
        .iter()
        .find(|block| matches!(block, spes_data::RichBlock::Table(_)))
        .expect("the rich document contains a table")
    else {
        panic!("the table block exists");
    };
    table
        .rows
        .first()
        .map(|row| row.cells.iter().map(|cell| cell.header).collect())
        .unwrap_or_default()
}

fn run_automation() -> Report {
    let report = Arc::new(Mutex::new(Report::default()));
    let context_slot = Arc::new(Mutex::new(None));
    let file_path = std::env::temp_dir().join(format!(
        "spes-runtime-automation-{}.txt",
        std::process::id()
    ));
    std::fs::write(&file_path, b"spes clipboard file").expect("the clipboard fixture is written");
    let automation = Automation::new(
        Arc::clone(&report),
        Arc::clone(&context_slot),
        file_path.clone(),
    );
    let clipboard_available = automation.clipboard_available;
    let (done_sender, done_receiver) = mpsc::channel::<()>();
    let timeout_slot = Arc::clone(&context_slot);
    let timed_out = Arc::new(AtomicBool::new(false));
    let timeout_flag = Arc::clone(&timed_out);
    let watchdog = std::thread::spawn(move || {
        if done_receiver.recv_timeout(Duration::from_secs(90)).is_err() {
            timeout_flag.store(true, Ordering::Relaxed);
            if let Some(context) = timeout_slot.lock().expect("context slot lock").as_ref() {
                context.exit();
            }
        }
    });
    run(automation, vec![main_options()]);
    let _ = done_sender.send(());
    watchdog.join().expect("the watchdog joins");
    let _ = std::fs::remove_file(&file_path);
    let mut report = Arc::try_unwrap(report)
        .expect("the automation released its report")
        .into_inner()
        .expect("the report lock is healthy");
    report.clipboard_skipped = !clipboard_available;
    if !clipboard_available {
        eprintln!(
            "system clipboard access is unavailable in this session; skipping clipboard round trip"
        );
    }
    assert!(
        !timed_out.load(Ordering::Relaxed),
        "the real window automation completes before the watchdog timeout"
    );
    report
}

fn main() {
    let report = run_automation();
    assert!(
        report.failures.is_empty(),
        "real window automation failures:\n{}",
        report.failures.join("\n")
    );
    assert!(
        report.completed,
        "the real window automation closes its main window"
    );
    assert!(
        report.outcomes.contains(&FrameOutcome::Rendered),
        "the real window automation renders at least one frame"
    );
    assert!(
        report.outcomes.contains(&FrameOutcome::Outdated)
            && report.outcomes.contains(&FrameOutcome::Lost)
            && report.outcomes.contains(&FrameOutcome::Skipped),
        "the injected surface outcomes were observed"
    );
    assert!(
        report.captures.len() >= 2,
        "the real window automation captures frames"
    );
    println!(
        "real window automation passed: {} frames, {} captures, {} closed views{}",
        report.outcomes.len(),
        report.captures.len(),
        report.closed.len(),
        if report.clipboard_skipped {
            " (clipboard unavailable in session)"
        } else {
            ""
        }
    );
}
