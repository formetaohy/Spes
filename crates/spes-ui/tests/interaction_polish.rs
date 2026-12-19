use spes_data::{Path, Value};
use spes_document::{CursorStyle, NodeId, Role};
use spes_geometry::{Point, Size};
use spes_image::{ImageData, ImageSource};
use spes_locale::Locale;
use spes_text::SpellingIssue;
use spes_transfer::{DropEffect, TransferData, TransferFormat};
use spes_ui::{SemanticAction, Ui, UiEvent};

const CURSOR: &str = r##"
[data]
mode = "brush"
hx = 3

[ui]
width = 200
height = 160

[[ui.children]]
name = "canvas"
position = "absolute"
left = 0
top = 0
width = 200
height = 160
pointer = true
cursor = "crosshair"
cursor_image = "{mode}"
cursor_hotspot_x = "{hx}"
cursor_hotspot_y = 4

[[ui.children.children]]
name = "inner"
position = "absolute"
left = 20
top = 20
width = 40
height = 40
pointer = true

[[ui.children.children]]
name = "menu"
position = "absolute"
left = 100
top = 20
width = 40
height = 40
pointer = true
cursor = "pointer"
"##;

fn raster(width: u32, height: u32) -> ImageData {
    ImageData::new(
        width,
        height,
        vec![255; width as usize * height as usize * 4],
    )
}

#[test]
fn custom_cursor_images_inherit_bindings_and_fall_back_to_icons() {
    let mut ui = Ui::from_toml(CURSOR, Size::new(200.0, 160.0));
    let image = raster(16, 16);
    ui.define_image("brush", ImageSource::Raster(image.clone()));
    let request = ui.cursor_request_at(Point::new(30.0, 30.0));
    let custom = request
        .image()
        .expect("the inherited custom cursor resolves");
    assert_eq!(request.icon_style(), CursorStyle::Crosshair);
    assert_eq!(custom.name(), "brush");
    assert_eq!(custom.data(), &image);
    assert_eq!((custom.hotspot_x(), custom.hotspot_y()), (3, 4));

    let menu = ui.cursor_request_at(Point::new(110.0, 30.0));
    assert_eq!(menu.icon_style(), CursorStyle::Pointer);
    assert!(menu.image().is_none());

    ui.store_mut()
        .set(&Path::parse("mode"), Value::Text("missing".into()));
    ui.update();
    let fallback = ui.cursor_request_at(Point::new(30.0, 30.0));
    assert_eq!(fallback.icon_style(), CursorStyle::Crosshair);
    assert!(fallback.image().is_none());

    ui.store_mut()
        .set(&Path::parse("mode"), Value::Text("brush".into()));
    ui.store_mut().set(&Path::parse("hx"), Value::Int(5));
    ui.update();
    let moved = ui.cursor_request_at(Point::new(30.0, 30.0));
    assert_eq!(
        moved
            .image()
            .map(|image| (image.hotspot_x(), image.hotspot_y())),
        Some((5, 4))
    );
}

#[test]
#[should_panic(expected = "cursor hotspot")]
fn cursor_hotspots_must_lie_inside_the_image() {
    let mut ui = Ui::from_toml(CURSOR, Size::new(200.0, 160.0));
    ui.define_image("brush", ImageSource::Raster(raster(2, 2)));
    ui.store_mut().set(&Path::parse("hx"), Value::Int(5));
    ui.update();
    ui.cursor_request_at(Point::new(30.0, 30.0));
}

const SPELL_EDITOR: &str = r##"
[data]
note = "teh wrld"

[i18n]
default = "en-US"

[i18n.messages.zh-CN]
"spes-edit-no-suggestions" = "无建议"

[ui]
width = 300
height = 100

[[ui.children]]
name = "editor"
role = "multiline_text_input"
text = "{note}"
spellcheck = true
pointer = true
focusable = true
position = "absolute"
left = 10
top = 10
width = 260
height = 80
font_size = 16
"##;

fn menu_item(ui: &Ui, label: &str) -> spes_ui::SemanticsNode {
    ui.semantics()
        .nodes
        .into_iter()
        .find(|node| node.role == Role::MenuItem && node.label.as_deref() == Some(label))
        .unwrap_or_else(|| panic!("the context menu shows {label:?}"))
}

fn latest_spell_request(ui: &mut Ui, editor: NodeId) -> spes_ui::SpellRequest {
    ui.take_spell_requests()
        .into_iter()
        .filter(|request| request.node == editor)
        .max_by_key(|request| request.revision)
        .expect("the editor requests a spelling check")
}

#[test]
fn spellcheck_context_menu_applies_suggestions_and_localizes_empty_state() {
    let mut ui = Ui::from_toml(SPELL_EDITOR, Size::new(300.0, 100.0));
    let editor = ui.document().find("editor").unwrap();
    let request = latest_spell_request(&mut ui, editor);
    let issue = SpellingIssue::new(0, 3, "teh", vec!["the".to_string(), "ten".to_string()]);
    assert!(ui.apply_spell_issues(editor, request.revision, vec![issue]));

    assert!(ui.open_context_menu(Point::new(18.0, 22.0)));
    let the = menu_item(&ui, "the");
    assert!(!the.disabled);
    assert!(!menu_item(&ui, "ten").disabled);
    let the_id = the.id;
    ui.semantic_action_id(the_id, SemanticAction::Click);
    assert!(!ui.menu_open());
    assert_eq!(ui.focused(), Some(editor));
    assert_eq!(
        ui.store().expect(&Path::parse("note")).as_text(),
        "the wrld"
    );
    assert!(ui.undo());
    assert_eq!(
        ui.store().expect(&Path::parse("note")).as_text(),
        "teh wrld"
    );

    let request = latest_spell_request(&mut ui, editor);
    let empty = SpellingIssue::new(0, 3, "teh", Vec::new());
    assert!(ui.apply_spell_issues(editor, request.revision, vec![empty]));
    assert!(ui.open_context_menu(Point::new(18.0, 22.0)));
    assert!(menu_item(&ui, "No suggestions").disabled);
    ui.close_menu();

    assert!(ui.set_locale(Locale::parse("zh-CN")));
    let request = latest_spell_request(&mut ui, editor);
    let empty = SpellingIssue::new(0, 3, "teh", Vec::new());
    assert!(ui.apply_spell_issues(editor, request.revision, vec![empty]));
    assert!(ui.open_context_menu(Point::new(18.0, 22.0)));
    assert!(menu_item(&ui, "无建议").disabled);
}

const DRAG: &str = r##"
[data]
caption = "hello"
rtf = '{\rtf1\ansi hello}'

[ui]
width = 300
height = 120

[[ui.children]]
name = "source"
position = "absolute"
left = 10
top = 10
width = 80
height = 50
pointer = true
drag_source = { text = "{caption}", html = "<b>{caption}</b>", rtf = "{rtf}", image = "logo" }

[[ui.children]]
name = "target"
position = "absolute"
left = 120
top = 10
width = 140
height = 80
background = "#000000"
drop_target = true

[ui.children.states.dragover]
background = "#ffffff"
"##;

fn background(ui: &Ui, node: spes_document::NodeId) -> [u8; 4] {
    ui.resolved(node)
        .unwrap()
        .style
        .background
        .solid_color()
        .expect("expected a solid background")
        .to_rgba8()
}

#[test]
fn drag_sources_carry_rtf_and_images_and_targets_style_dragover() {
    let mut ui = Ui::from_toml(DRAG, Size::new(300.0, 120.0));
    let pixels = vec![255, 0, 0, 255, 0, 255, 0, 255];
    ui.define_image(
        "logo",
        ImageSource::Raster(ImageData::new(2, 1, pixels.clone())),
    );
    let (_, data) = ui
        .drag_source_at(Point::new(20.0, 20.0))
        .expect("the source resolves its drag payload");
    assert_eq!(data.raw_rtf(), Some("{\\rtf1\\ansi hello}"));
    assert_eq!(data.raw_html(), Some("<b>hello</b>"));
    assert_eq!(
        data.image()
            .map(|image| (image.width(), image.height(), image.pixels().to_vec())),
        Some((2, 1, pixels))
    );
    assert!(data.supports(TransferFormat::Rtf));
    assert!(data.supports(TransferFormat::Image));

    let target = ui.document().find("target").unwrap();
    assert_eq!(background(&ui, target), [0, 0, 0, 255]);
    ui.take_events();
    assert_eq!(
        ui.drag_hover(
            Point::new(160.0, 40.0),
            &TransferData::from_text("drop"),
            DropEffect::COPY | DropEffect::MOVE,
        ),
        DropEffect::COPY
    );
    assert_eq!(ui.drag_target(), Some(target));
    assert_eq!(background(&ui, target), [255, 255, 255, 255]);
    assert!(ui.take_events().iter().any(|event| matches!(
        event,
        UiEvent::DragOver {
            target: Some(node),
            effect: DropEffect::COPY,
        } if *node == target
    )));

    ui.drag_leave();
    assert_eq!(ui.drag_target(), None);
    assert_eq!(background(&ui, target), [0, 0, 0, 255]);

    assert_eq!(
        ui.drag_hover(
            Point::new(160.0, 40.0),
            &TransferData::from_text("drop"),
            DropEffect::COPY,
        ),
        DropEffect::COPY
    );
    assert_eq!(background(&ui, target), [255, 255, 255, 255]);
    assert_eq!(
        ui.drop_data(
            Point::new(160.0, 40.0),
            TransferData::from_text("drop"),
            DropEffect::COPY,
        ),
        DropEffect::COPY
    );
    assert_eq!(background(&ui, target), [0, 0, 0, 255]);
}

#[test]
fn layered_backgrounds_bind_and_gradient_borders_paint() {
    let source = r##"
        [data]
        layers = ["#ff0000", "#0000ff"]

        [ui]
        width = 200
        height = 120
        background = "#000000"

        [[ui.children]]
        name = "layers"
        position = "absolute"
        left = 10
        top = 10
        width = 80
        height = 40
        background = "{layers}"
        border_width = 4
        border_gradient = { from = "#ff0000", to = "#0000ff", direction = "horizontal" }

        [[ui.children]]
        name = "inline"
        position = "absolute"
        left = 100
        top = 10
        width = 80
        height = 40
        background = [
            { from = "#00ff00", to = "#00ff00" },
            { from = "#0000ff", to = "#0000ff" },
        ]
        "##;
    let mut ui = Ui::from_toml(source, Size::new(200.0, 120.0));
    let layers_id = ui.document().find("layers").unwrap();
    let layers = &ui.resolved(layers_id).unwrap().style;
    assert_eq!(layers.background.layers().len(), 2);
    assert_eq!(
        layers.background.layers()[0],
        spes_document::BackgroundLayer::Solid(spes_color::Color::from_hex("#ff0000"))
    );
    assert_eq!(
        layers.background.layers()[1],
        spes_document::BackgroundLayer::Solid(spes_color::Color::from_hex("#0000ff"))
    );
    assert!(layers.border_gradient.is_some());
    let inline_id = ui.document().find("inline").unwrap();
    assert_eq!(
        ui.resolved(inline_id)
            .unwrap()
            .style
            .background
            .layers()
            .len(),
        2
    );
    let listed: Vec<_> = ui
        .scene()
        .instances()
        .iter()
        .filter(|instance| instance.rect == [10.0, 10.0, 80.0, 40.0])
        .collect();
    assert_eq!(listed.len(), 3);
    assert_eq!(
        listed
            .iter()
            .filter(|instance| instance.border_widths == [0.0; 4])
            .count(),
        2
    );
    let border = listed
        .iter()
        .find(|instance| instance.border_widths == [4.0; 4])
        .expect("the gradient border instance exists");
    assert!(border.border_gradient > 0);

    ui.store_mut().set(
        &Path::parse("layers"),
        Value::List(vec![Value::Text("#00ff00".into())]),
    );
    ui.update();
    assert_eq!(
        ui.resolved(layers_id)
            .unwrap()
            .style
            .background
            .layers()
            .len(),
        1
    );
    assert_eq!(
        ui.scene()
            .instances()
            .iter()
            .filter(|instance| instance.rect == [10.0, 10.0, 80.0, 40.0])
            .count(),
        1
    );
}
