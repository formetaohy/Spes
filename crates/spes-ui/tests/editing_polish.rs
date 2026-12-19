use spes_data::{Path, Value};
use spes_document::{CursorStyle, Role};
use spes_geometry::{Point, Size};
use spes_locale::Locale;
use spes_transfer::{DropEffect, TransferData};
use spes_ui::{Key, KeyInput, KeyState, NamedKey, SemanticAction, Ui, UiEvent};

const LINK: &str = r##"
[data]
url = "https://spes.dev"

[ui]
width = 200
height = 60

[[ui.children]]
name = "link"
role = "link"
text = "Spes"
href = "{url}"
position = "absolute"
left = 10
top = 10
width = 120
height = 30
font_size = 18
color = "#ffffff"
"##;

#[test]
fn link_nodes_activate_by_pointer_semantics_and_keyboard() {
    let mut ui = Ui::from_toml(LINK, Size::new(200.0, 60.0));
    let link = ui.document().find("link").unwrap();
    assert_eq!(ui.cursor_at(Point::new(20.0, 20.0)), CursorStyle::Pointer);
    let semantics = ui.semantics();
    let node = semantics
        .nodes
        .iter()
        .find(|node| node.id.node() == Some(link))
        .expect("the link has semantics");
    assert_eq!(node.role, Role::Link);
    assert_eq!(node.label.as_deref(), Some("Spes"));
    assert_eq!(node.description.as_deref(), Some("https://spes.dev"));
    assert!(node.clickable && node.focusable);

    assert_eq!(
        ui.semantic_action(link, SemanticAction::Click),
        Some(UiEvent::LinkActivated {
            node: link,
            target: "https://spes.dev".into(),
        })
    );
    ui.take_events();
    ui.set_focus(Some(link));
    assert!(
        ui.key(KeyInput::new(
            Key::Named(NamedKey::Enter),
            KeyState::Pressed
        ))
        .is_none()
    );
    assert_eq!(
        ui.key(KeyInput::new(
            Key::Named(NamedKey::Enter),
            KeyState::Released
        )),
        Some(UiEvent::LinkActivated {
            node: link,
            target: "https://spes.dev".into(),
        })
    );

    ui.store_mut().set(
        &Path::parse("url"),
        Value::Text("https://example.com".into()),
    );
    ui.update();
    assert_eq!(
        ui.semantic_action(link, SemanticAction::Click),
        Some(UiEvent::LinkActivated {
            node: link,
            target: "https://example.com".into(),
        })
    );
}

const EDITOR: &str = r##"
[data]
value = "hello"

[i18n]
default = "en-US"

[i18n.messages.zh-CN]
"spes-edit-select-all" = "全选"
"spes-edit-copy" = "复制"

[ui]
width = 260
height = 80

[[ui.children]]
name = "field"
role = "text_input"
text = "{value}"
pointer = true
focusable = true
position = "absolute"
left = 10
top = 10
width = 220
height = 30
font_size = 16
"##;

fn menu_item(ui: &Ui, label: &str) -> spes_ui::SemanticsNode {
    ui.semantics()
        .nodes
        .into_iter()
        .find(|node| node.role == Role::MenuItem && node.label.as_deref() == Some(label))
        .unwrap_or_else(|| panic!("the context menu shows {label:?}"))
}

fn click_menu_item(ui: &mut Ui, label: &str) {
    let item = menu_item(ui, label);
    let id = item.id;
    ui.semantic_action_id(id, SemanticAction::Click);
}

#[test]
fn editable_context_menu_localizes_tracks_selection_and_runs_commands() {
    let mut ui = Ui::from_toml(EDITOR, Size::new(260.0, 80.0));
    let field = ui.document().find("field").unwrap();
    assert!(ui.open_context_menu(Point::new(30.0, 20.0)));
    assert!(ui.menu_open());
    assert_eq!(
        ui.semantics()
            .nodes
            .iter()
            .find(|node| node.id.node() == ui.focused())
            .map(|node| node.role),
        Some(Role::MenuItem)
    );
    let cut = menu_item(&ui, "Cut");
    let copy = menu_item(&ui, "Copy");
    assert!(cut.disabled && copy.disabled);
    assert!(!menu_item(&ui, "Paste").disabled);
    click_menu_item(&mut ui, "Select all");
    assert!(!ui.menu_open());
    assert_eq!(ui.focused(), Some(field));
    assert_eq!(ui.copy_selection().as_deref(), Some("hello"));

    ui.take_events();
    assert!(ui.open_context_menu(Point::new(30.0, 20.0)));
    let copy = menu_item(&ui, "Copy");
    assert!(!copy.disabled);
    click_menu_item(&mut ui, "Copy");
    let events = ui.take_events();
    assert!(events.iter().any(|event| matches!(
        event,
        UiEvent::CopyRequested(data) if data.plain_text().as_deref() == Some("hello")
    )));

    assert!(ui.set_locale(Locale::parse("zh-CN")));
    assert!(ui.open_context_menu(Point::new(30.0, 20.0)));
    let select_all = menu_item(&ui, "全选");
    let id = select_all.id;
    ui.semantic_action_id(id, SemanticAction::Click);
    assert_eq!(ui.copy_selection().as_deref(), Some("hello"));
    assert!(ui.open_context_menu(Point::new(30.0, 20.0)));
    assert!(!menu_item(&ui, "复制").disabled);
}

#[test]
fn password_context_menu_disables_clipboard_reads() {
    let source = r##"
        [data]
        secret = "hidden"

        [ui]
        width = 220
        height = 60

        [[ui.children]]
        name = "field"
        role = "password_input"
        text = "{secret}"
        pointer = true
        focusable = true
        position = "absolute"
        left = 10
        top = 10
        width = 180
        height = 30
    "##;
    let mut ui = Ui::from_toml(source, Size::new(220.0, 60.0));
    assert!(ui.open_context_menu(Point::new(30.0, 20.0)));
    assert!(menu_item(&ui, "Cut").disabled);
    assert!(menu_item(&ui, "Copy").disabled);
    assert!(!menu_item(&ui, "Paste").disabled);
    assert!(!menu_item(&ui, "Select all").disabled);
}

const DROP_FIELD: &str = r##"
[data]
name = "abc"

[ui]
width = 240
height = 60

[[ui.children]]
name = "field"
role = "text_input"
text = "{name}"
pointer = true
focusable = true
position = "absolute"
left = 0
top = 0
width = 220
height = 30
font_size = 16
"##;

#[test]
fn dropping_text_on_inputs_inserts_at_pointer_with_single_line_rules() {
    let mut ui = Ui::from_toml(DROP_FIELD, Size::new(240.0, 60.0));
    let field = ui.document().find("field").unwrap();
    let data = TransferData::from_text("X\r\nY");
    let effect = ui.drag_hover(
        Point::new(205.0, 15.0),
        &data,
        DropEffect::COPY | DropEffect::MOVE,
    );
    assert_eq!(effect, DropEffect::COPY);
    assert!(ui.take_events().iter().any(|event| matches!(
        event,
        UiEvent::DragOver {
            target: Some(target),
            effect: DropEffect::COPY
        } if *target == field
    )));
    assert_eq!(
        ui.drop_data(
            Point::new(205.0, 15.0),
            data,
            DropEffect::COPY | DropEffect::MOVE
        ),
        DropEffect::COPY
    );
    assert_eq!(ui.store().expect(&Path::parse("name")).as_text(), "abcX Y");
    let events = ui.take_events();
    assert!(events.iter().any(|event| matches!(
        event,
        UiEvent::Drop {
            target: Some(target),
            effect: DropEffect::COPY,
            ..
        } if *target == field
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        UiEvent::TextChanged { node, text } if *node == field && text == "abcX Y"
    )));

    assert_eq!(
        ui.drag_hover(
            Point::new(205.0, 15.0),
            &TransferData::from_files(vec!["/tmp/file.txt".into()]),
            DropEffect::COPY
        ),
        DropEffect::NONE
    );
}

#[test]
fn dropping_rich_content_on_rich_editors_inserts_formatted_content() {
    let source = r##"
        [data.note]
        blocks = [{ kind = "paragraph", runs = [{ text = "Hello" }] }]

        [ui]
        width = 300
        height = 100

        [[ui.children]]
        name = "editor"
        role = "multiline_text_input"
        text = "{note}"
        pointer = true
        focusable = true
        width = 280
        height = 80
    "##;
    let mut ui = Ui::from_toml(source, Size::new(300.0, 100.0));
    let editor = ui.document().find("editor").unwrap();
    let data = TransferData::from_html(
        "<p><strong>Bold</strong> tail</p>",
        Some("Bold tail".into()),
    );
    assert_eq!(
        ui.drop_data(Point::new(250.0, 20.0), data, DropEffect::COPY),
        DropEffect::COPY
    );
    let stored = ui.store().expect(&Path::parse("note"));
    let document = stored.as_document();
    assert!(document.plain_text().contains("Hello"));
    assert!(document.plain_text().contains("Bold tail"));
    let events = ui.take_events();
    assert!(events.iter().any(|event| matches!(
        event,
        UiEvent::Drop { target: Some(target), .. } if *target == editor
    )));
}
