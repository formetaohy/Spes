use spes_data::{Path, Value};
use spes_document::Dimension;
use spes_geometry::Size;
use spes_ui::{Ui, UiEvent};

const COMPUTED: &str = r##"
[data]
price = 10
quantity = 2
count = 0

[computed]
total = "= price * quantity"
summary = { label = "= 'Total: ' + text(total)" }
discounted = "= total > 15"

[actions]
bump = { set = { path = "count", value = "{= count + 1}" } }

[ui]
width = 400
height = 200
direction = "column"

[[ui.children]]
name = "label"
text = "Total: {= total} ({= summary.label})"
width = "{= 40 + quantity * 10}"
height = 20
visible = "{= discounted}"
"##;

#[test]
fn computed_values_drive_text_style_bindings_and_actions() {
    let mut ui = Ui::from_toml(COMPUTED, Size::new(400.0, 200.0));
    let label = ui.document().find("label").unwrap();
    let resolved = ui.resolved(label).unwrap();
    assert_eq!(resolved.text.as_deref(), Some("Total: 20 (Total: 20)"));
    assert_eq!(resolved.style.width, Dimension::Length(60.0));
    assert!(resolved.visible);
    assert_eq!(ui.store().expect(&Path::parse("total")), &Value::Int(20));

    let generation = ui.generation();
    ui.store_mut().set(&Path::parse("price"), Value::Int(5));
    ui.update();
    assert!(ui.generation() > generation);
    assert_eq!(
        ui.resolved(label).unwrap().text.as_deref(),
        Some("Total: 10 (Total: 10)")
    );
    assert!(!ui.resolved(label).unwrap().visible);
    assert_eq!(
        ui.store().expect(&Path::parse("summary.label")).as_text(),
        "Total: 10"
    );

    assert!(ui.invoke_action("bump", None));
    assert!(ui.invoke_action("bump", None));
    assert_eq!(ui.store().expect(&Path::parse("count")).as_int(), 2);

    ui.store_mut().set(&Path::parse("quantity"), Value::Int(4));
    ui.update();
    let resolved = ui.resolved(label).unwrap();
    assert_eq!(resolved.style.width, Dimension::Length(80.0));
    assert_eq!(resolved.text.as_deref(), Some("Total: 20 (Total: 20)"));
    assert!(resolved.visible);
}

const LIST: &str = r##"
[data]
items = [
    { price = 2, quantity = 3 },
    { price = 4, quantity = 5 },
]

[ui]
width = 240
height = 160

[[ui.children]]
name = "list"
direction = "column"
width = 240
height = 160
overflow = "scroll"
for_each = "items"
item_extent = 40

[[ui.children.children]]
name = "row"
height = 40

[[ui.children.children.children]]
name = "label"
text = "{= item.price * item.quantity}"
"##;

#[test]
fn scoped_expressions_track_item_dependencies() {
    let mut ui = Ui::from_toml(LIST, Size::new(240.0, 160.0));
    let texts = |ui: &Ui| {
        let list = ui.document().find("list").unwrap();
        let content = ui.document().list_content(list).unwrap();
        ui.document()
            .node(content)
            .children()
            .iter()
            .flat_map(|slot| ui.document().subtree(*slot))
            .filter_map(|id| ui.resolved(id).and_then(|node| node.text.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(texts(&ui), vec!["6".to_string(), "20".to_string()]);
    ui.store_mut()
        .set(&Path::parse("items.0.price"), Value::Int(7));
    ui.update();
    assert_eq!(texts(&ui), vec!["21".to_string(), "20".to_string()]);
}

const ONCE: &str = r##"
[data]
count = 0
last = 0
label = ""

[actions.tick]
ops = [
    { add = { path = "count", by = 1 } },
    { set = { path = "last", value = "{= event.count}" } },
    { set = { path = "label", value = "{= event.name}" } },
]

[timers.toast]
delay_ms = 100
action = "tick"

[ui]
width = 120
height = 80
"##;

fn seconds(value: f64) -> f64 {
    value / 1000.0
}

fn assert_deadline(ui: &Ui, expected_ms: f64) {
    let actual = ui.next_timer_deadline().expect("a timer deadline");
    assert!(
        (actual - seconds(expected_ms)).abs() < 1e-6,
        "expected {expected_ms} ms, found {} ms",
        actual * 1000.0
    );
}

#[test]
fn one_shot_timer_fires_with_payload_and_can_restart() {
    let mut ui = Ui::from_toml(ONCE, Size::new(120.0, 80.0));
    assert_deadline(&ui, 100.0);
    assert!(!ui.advance(0.04));
    assert_eq!(ui.store().expect(&Path::parse("count")).as_int(), 0);
    assert_deadline(&ui, 60.0);
    assert!(ui.take_events().is_empty());

    assert!(!ui.advance(0.07));
    assert_eq!(ui.store().expect(&Path::parse("count")).as_int(), 1);
    assert_eq!(ui.store().expect(&Path::parse("last")).as_int(), 1);
    assert_eq!(ui.store().expect(&Path::parse("label")).as_text(), "toast");
    assert!(!ui.can_undo());
    assert!(ui.next_timer_deadline().is_none());
    assert!(ui.take_events().iter().any(|event| matches!(
        event,
        UiEvent::Action { name, target: None } if name == "tick"
    )));

    assert!(!ui.advance(0.2));
    assert_eq!(ui.store().expect(&Path::parse("count")).as_int(), 1);
    assert!(ui.restart_timer("toast"));
    assert!(!ui.restart_timer("missing"));
    assert_deadline(&ui, 100.0);
    assert!(!ui.advance(0.1));
    assert_eq!(ui.store().expect(&Path::parse("count")).as_int(), 2);
    assert_eq!(ui.store().expect(&Path::parse("last")).as_int(), 1);
    assert!(ui.next_timer_deadline().is_none());
}

const REPEAT: &str = r##"
[data]
count = 0
enabled = true

[actions]
tick = { add = { path = "count", by = 1 } }
disable = { set = { path = "enabled", value = false } }
enable = { set = { path = "enabled", value = true } }
restart = { restart_timer = { timer = "poll" } }

[timers.poll]
delay_ms = 50
interval_ms = 100
action = "tick"
enabled = "{enabled}"

[ui]
width = 120
height = 80
"##;

#[test]
fn repeating_timers_reschedule_coalesce_and_honor_enabled_and_restart() {
    let mut ui = Ui::from_toml(REPEAT, Size::new(120.0, 80.0));
    assert_deadline(&ui, 50.0);
    ui.advance(0.05);
    assert_eq!(ui.store().expect(&Path::parse("count")).as_int(), 1);
    assert_deadline(&ui, 100.0);
    ui.advance(0.1);
    assert_eq!(ui.store().expect(&Path::parse("count")).as_int(), 2);
    assert_deadline(&ui, 100.0);
    ui.advance(0.35);
    assert_eq!(ui.store().expect(&Path::parse("count")).as_int(), 3);
    assert_deadline(&ui, 50.0);

    assert!(ui.invoke_action("disable", None));
    assert!(ui.next_timer_deadline().is_none());
    ui.advance(0.2);
    assert_eq!(ui.store().expect(&Path::parse("count")).as_int(), 3);

    assert!(ui.invoke_action("enable", None));
    assert_deadline(&ui, 50.0);
    ui.advance(0.05);
    assert_eq!(ui.store().expect(&Path::parse("count")).as_int(), 4);
    assert_deadline(&ui, 100.0);

    assert!(ui.invoke_action("restart", None));
    assert_deadline(&ui, 50.0);
    ui.advance(0.02);
    assert_eq!(ui.store().expect(&Path::parse("count")).as_int(), 4);
    assert_deadline(&ui, 30.0);
    ui.advance(0.031);
    assert_eq!(ui.store().expect(&Path::parse("count")).as_int(), 5);
}
