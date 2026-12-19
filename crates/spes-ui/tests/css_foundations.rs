use spes_data::{Path, Value};
use spes_document::ColorScheme;
use spes_geometry::{Point, Size};
use spes_ui::{SemanticAction, SemanticId, Ui, UiEvent};

fn rgba(ui: &Ui, id: spes_document::NodeId) -> [u8; 4] {
    ui.resolved(id)
        .unwrap()
        .style
        .background
        .solid_color()
        .expect("expected a solid background")
        .to_rgba8()
}

#[test]
fn variables_inherit_override_rebind_and_fall_back_to_theme() {
    let source = r##"
        [data]
        tone = "#112233"

        [theme]
        accent = "#445566"

        [ui]
        width = 160
        height = 100
        variables = { surface = "$accent", tone = "{tone}", size = 40 }
        background = "var(--surface)"

        [[ui.children]]
        name = "card"
        pointer = true
        width = 100
        height = 60
        variables = { "--surface" = "#abcdef", pad = "var(--size)" }
        padding = "var(--pad)"
        background = "$surface"
        border_width = 2
        border_color = "var(--tone)"
        states.hover = { variables = { surface = "#ff0000" }, background = "$surface" }

        [[ui.children.children]]
        name = "label"
        text = "label"
        color = "$accent"

        [[ui.children.children]]
        name = "scoped"
        pointer = true
        variables = { accent = "#00ff00" }
        color = "$accent"
        background = "var(--missing_surface, #fafafa)"
        width = "var(--missing_width, 33)"
        height = 10

        [[ui.children]]
        name = "span_probe"
        width = 40
        height = 10
        spans = [
            { text = "A", color = "var(--surface)", font_size = "var(--span_size, 12)" },
        ]
    "##;
    let mut ui = Ui::from_toml(source, Size::new(160.0, 100.0));
    let root = ui.document().root();
    let card = ui.document().find("card").unwrap();
    let label = ui.document().find("label").unwrap();
    let scoped = ui.document().find("scoped").unwrap();

    assert_eq!(rgba(&ui, root), [0x44, 0x55, 0x66, 0xff]);
    assert_eq!(rgba(&ui, card), [0xab, 0xcd, 0xef, 0xff]);
    assert_eq!(
        ui.resolved(card).unwrap().style.border_color.top.to_rgba8(),
        [0x11, 0x22, 0x33, 0xff]
    );
    assert_eq!(ui.resolved(card).unwrap().style.padding.left, 40.0);
    assert_eq!(
        ui.resolved(label).unwrap().style.text.color.to_rgba8(),
        [0x44, 0x55, 0x66, 0xff]
    );
    assert_eq!(
        ui.resolved(scoped).unwrap().style.text.color.to_rgba8(),
        [0x00, 0xff, 0x00, 0xff]
    );
    assert_eq!(rgba(&ui, scoped), [0xfa, 0xfa, 0xfa, 0xff]);
    assert_eq!(
        ui.resolved(scoped).unwrap().style.width,
        spes_document::Dimension::Length(33.0)
    );
    let span_probe = ui.document().find("span_probe").unwrap();
    let span_style = ui.resolved(span_probe).unwrap().spans[0].style.clone();
    assert_eq!(
        span_style.color.unwrap().to_rgba8(),
        [0x44, 0x55, 0x66, 0xff]
    );
    assert_eq!(span_style.size, Some(12.0));

    ui.store_mut()
        .set(&Path::parse("tone"), Value::Text("#998877".into()));
    ui.update();
    assert_eq!(
        ui.resolved(card).unwrap().style.border_color.top.to_rgba8(),
        [0x99, 0x88, 0x77, 0xff]
    );

    let card_rect = *ui.rect(card).unwrap();
    let hover = Point::new(
        card_rect.origin.x + card_rect.size.width - 2.0,
        card_rect.origin.y + card_rect.size.height - 2.0,
    );
    ui.pointer_move(hover);
    assert_eq!(rgba(&ui, card), [0xff, 0x00, 0x00, 0xff]);
    ui.pointer_leave();
    assert_eq!(rgba(&ui, card), [0xab, 0xcd, 0xef, 0xff]);
}

#[test]
fn variable_cascade_resolves_state_and_variant_overrides_for_base_properties() {
    let source = r##"
        [data]
        secondary = "#00aa00"

        [queries.wide]
        min_width = 100

        [ui]
        width = 200
        height = 100
        variables = { accent = "#ff0000", border = "2px solid", secondary = "{secondary}" }

        [[ui.children]]
        name = "tile"
        pointer = true
        width = 100
        height = 50
        background = "var(--accent)"
        padding = "var(--pad, 6)"
        border_color = "var(--border_color, #333333)"
        border_width = "var(--border_width, 4)"
        font_size = "var(--missing_size, 18)"
        color = "light-dark(var(--accent), var(--secondary))"

        [ui.children.states.hover]
        variables = { accent = "#0000ff", secondary = "#00ffff" }

        [ui.children.variants.wide]
        variables = { border_width = 9, pad = 10 }
    "##;
    let mut ui = Ui::from_toml(source, Size::new(200.0, 100.0));
    let tile = ui.document().find("tile").unwrap();
    let style = ui.resolved(tile).unwrap().style.clone();
    assert_eq!(rgb(&style.background), [0xff, 0x00, 0x00, 0xff]);
    assert_eq!(style.padding.left, 10.0);
    assert_eq!(style.border_width.top, 9.0);
    assert_eq!(style.text.size, 18.0);

    let rect = *ui.rect(tile).unwrap();
    ui.pointer_move(Point::new(rect.origin.x + 5.0, rect.origin.y + 5.0));
    let hovered = ui.resolved(tile).unwrap().style.clone();
    assert_eq!(rgb(&hovered.background), [0x00, 0x00, 0xff, 0xff]);
    assert_eq!(hovered.text.color.to_rgba8(), [0x00, 0x00, 0xff, 0xff]);
    assert!(ui.set_color_scheme(ColorScheme::Dark));
    assert_eq!(
        ui.resolved(tile).unwrap().style.text.color.to_rgba8(),
        [0x00, 0xff, 0xff, 0xff]
    );
    ui.pointer_leave();
    assert_eq!(
        rgb(&ui.resolved(tile).unwrap().style.background),
        [0xff, 0x00, 0x00, 0xff]
    );
    assert_eq!(
        ui.resolved(tile).unwrap().style.text.color.to_rgba8(),
        [0x00, 0xaa, 0x00, 0xff]
    );
}

fn rgb(background: &spes_document::Background) -> [u8; 4] {
    background
        .solid_color()
        .expect("expected a solid color background")
        .to_rgba8()
}

#[test]
fn inherited_typography_propagates_through_descendants_and_zoom() {
    let source = r##"
        [data]
        brand = "#ff0000"

        [ui]
        width = 220
        height = 120
        font_size = 20
        font_weight = 700
        letter_spacing = 2
        text_align = "center"
        max_lines = 1
        text_overflow = "ellipsis"
        color = "{brand}"

        [[ui.children]]
        name = "panel"

        [[ui.children.children]]
        name = "own_size"
        text = "Own"
        font_size = 10

        [[ui.children.children]]
        name = "inherited_size"
        text = "Inherited"

        [[ui.children]]
        name = "zoom_parent"
        zoom = 2

        [[ui.children.children]]
        name = "zoom_child"
        text = "Zoom"

        [[ui.children]]
        name = "scheme_parent"
        color = "light-dark(#111111, #eeeeee)"

        [[ui.children.children]]
        name = "scheme_child"
        text = "Scheme"
    "##;
    let mut ui = Ui::from_toml(source, Size::new(220.0, 120.0));
    let own_size = ui.document().find("own_size").unwrap();
    let inherited_size = ui.document().find("inherited_size").unwrap();
    let zoom_child = ui.document().find("zoom_child").unwrap();
    let scheme_child = ui.document().find("scheme_child").unwrap();

    let own = ui.resolved(own_size).unwrap();
    assert_eq!(own.style.text.size, 10.0);
    assert_eq!(own.style.text.color.to_rgba8(), [0xff, 0x00, 0x00, 0xff]);
    assert_eq!(own.style.text.weight, 700);
    assert_eq!(own.style.text.letter_spacing, 2.0);
    assert_eq!(own.style.text.align, spes_document::TextAlign::Center);
    assert_eq!(own.style.text.max_lines, None);
    assert_eq!(own.style.text.overflow, spes_document::TextOverflow::Clip);
    let inherited = ui.resolved(inherited_size).unwrap();
    assert_eq!(inherited.style.text.size, 20.0);
    assert_eq!(
        inherited.style.text.color.to_rgba8(),
        [0xff, 0x00, 0x00, 0xff]
    );
    let zoomed = ui.resolved(zoom_child).unwrap();
    assert_eq!(zoomed.style.text.size, 40.0);
    assert_eq!(zoomed.effective_zoom, 2.0);

    ui.store_mut()
        .set(&Path::parse("brand"), Value::Text("#0000ff".into()));
    ui.update();
    assert_eq!(
        ui.resolved(inherited_size)
            .unwrap()
            .style
            .text
            .color
            .to_rgba8(),
        [0x00, 0x00, 0xff, 0xff]
    );
    assert_eq!(ui.resolved(own_size).unwrap().style.text.size, 10.0);
    assert_eq!(ui.resolved(zoom_child).unwrap().style.text.size, 40.0);

    assert_eq!(
        ui.resolved(scheme_child)
            .unwrap()
            .style
            .text
            .color
            .to_rgba8(),
        [0x11, 0x11, 0x11, 0xff]
    );
    assert!(ui.set_color_scheme(ColorScheme::Dark));
    assert_eq!(
        ui.resolved(scheme_child)
            .unwrap()
            .style
            .text
            .color
            .to_rgba8(),
        [0xee, 0xee, 0xee, 0xff]
    );
}

#[test]
fn visibility_and_pointer_events_shape_hit_paint_semantics_and_actions() {
    let source = r##"
        [ui]
        width = 200
        height = 100

        [[ui.children]]
        name = "box"
        position = "absolute"
        left = 0
        top = 0
        width = 100
        height = 50
        pointer = true
        visibility = "hidden"
        background = "#ff0000"

        [[ui.children.children]]
        name = "shown_child"
        position = "absolute"
        left = 10
        top = 10
        width = 20
        height = 20
        pointer = true
        visibility = "visible"
        background = "#00ff00"

        [[ui.children]]
        name = "pe"
        position = "absolute"
        left = 120
        top = 0
        width = 60
        height = 60
        pointer = true
        pointer_events = "none"
        background = "#0000ff"

        [[ui.children.children]]
        name = "pe_child"
        position = "absolute"
        left = 0
        top = 0
        width = 20
        height = 20
        pointer = true
        pointer_events = "auto"
        background = "#ffff00"

        [[ui.children.children]]
        name = "pe_inherited"
        position = "absolute"
        left = 30
        top = 30
        width = 20
        height = 20
        pointer = true
        background = "#00ffff"
    "##;
    let mut ui = Ui::from_toml(source, Size::new(200.0, 100.0));
    let box_node = ui.document().find("box").unwrap();
    let shown_child = ui.document().find("shown_child").unwrap();
    let pe = ui.document().find("pe").unwrap();
    let pe_child = ui.document().find("pe_child").unwrap();
    let pe_inherited = ui.document().find("pe_inherited").unwrap();

    assert_eq!(ui.rect(box_node).unwrap().size, Size::new(100.0, 50.0));
    assert_eq!(ui.hit_test(Point::new(5.0, 40.0)), None);
    assert_eq!(ui.hit_test(Point::new(15.0, 15.0)), Some(shown_child));
    assert_eq!(ui.hit_test(Point::new(145.0, 40.0)), None);
    assert_eq!(ui.hit_test(Point::new(125.0, 10.0)), Some(pe_child));
    assert_eq!(ui.hit_test(Point::new(160.0, 40.0)), None);
    assert_eq!(
        ui.resolved(pe_inherited).unwrap().style.pointer_events,
        spes_document::PointerEvents::None
    );

    let semantics = ui.semantics();
    assert!(
        !semantics
            .nodes
            .iter()
            .any(|node| node.id == SemanticId::Node(box_node))
    );
    assert!(
        semantics
            .nodes
            .iter()
            .any(|node| node.id == SemanticId::Node(shown_child))
    );
    assert!(
        semantics
            .nodes
            .iter()
            .any(|node| node.id == SemanticId::Node(pe))
    );
    assert!(matches!(
        ui.semantic_action(pe, SemanticAction::Click),
        Some(UiEvent::Click(id)) if id == pe
    ));

    let hidden_instances = ui.scene().instances().len();
    let mut shown_style = ui.document().node(box_node).style().clone();
    shown_style.visibility = spes_document::Visibility::Visible;
    ui.document_mut().set_style(box_node, shown_style);
    ui.update();
    assert_eq!(ui.hit_test(Point::new(5.0, 40.0)), Some(box_node));
    assert!(ui.scene().instances().len() > hidden_instances);
}

#[test]
fn order_reorders_layout_paint_hit_and_reacts_to_bindings() {
    let source = r##"
        [data]
        first_order = 0

        [ui]
        width = 180
        height = 100
        direction = "row"

        [[ui.children]]
        name = "a"
        width = 60
        height = 50
        order = "{first_order}"
        pointer = true
        background = "#ff0000"

        [[ui.children]]
        name = "b"
        width = 60
        height = 50
        order = -1
        pointer = true
        background = "#00ff00"

        [[ui.children]]
        name = "c"
        width = 60
        height = 50
        order = 1
        pointer = true
        background = "#0000ff"

        [[ui.children]]
        name = "low"
        position = "absolute"
        left = 0
        top = 60
        width = 50
        height = 40
        order = 1
        pointer = true
        background = "#111111"

        [[ui.children]]
        name = "high"
        position = "absolute"
        left = 0
        top = 60
        width = 50
        height = 40
        order = 5
        pointer = true
        background = "#222222"
    "##;
    let mut ui = Ui::from_toml(source, Size::new(180.0, 100.0));
    let a = ui.document().find("a").unwrap();
    let b = ui.document().find("b").unwrap();
    let c = ui.document().find("c").unwrap();
    let high = ui.document().find("high").unwrap();
    assert_eq!(ui.rect(b).unwrap().origin.x, 0.0);
    assert_eq!(ui.rect(a).unwrap().origin.x, 60.0);
    assert_eq!(ui.rect(c).unwrap().origin.x, 120.0);
    assert_eq!(ui.hit_test(Point::new(30.0, 25.0)), Some(b));
    assert_eq!(ui.hit_test(Point::new(90.0, 25.0)), Some(a));
    assert_eq!(ui.hit_test(Point::new(150.0, 25.0)), Some(c));
    assert_eq!(ui.hit_test(Point::new(25.0, 80.0)), Some(high));

    ui.store_mut()
        .set(&Path::parse("first_order"), Value::Int(2));
    ui.update();
    assert_eq!(ui.rect(b).unwrap().origin.x, 0.0);
    assert_eq!(ui.rect(c).unwrap().origin.x, 60.0);
    assert_eq!(ui.rect(a).unwrap().origin.x, 120.0);
    assert_eq!(ui.hit_test(Point::new(90.0, 25.0)), Some(c));
}

#[test]
fn media_and_preference_queries_update_variants() {
    let source = r##"
        [queries]
        landscape = { orientation = "landscape", min_width = 150, min_aspect_ratio = "3/2" }
        dark = { color_scheme = "dark" }
        calm = { reduced_motion = true }
        contrast = { high_contrast = true }

        [ui]
        width = "100%"
        height = "100%"

        [[ui.children]]
        name = "probe"
        width = 20
        height = 20
        background = "#000000"

        [ui.children.variants.landscape]
        width = 40

        [ui.children.variants.dark]
        background = "#112233"

        [ui.children.variants.calm]
        opacity = 0.5

        [ui.children.variants.contrast]
        border_width = 3
    "##;
    let mut ui = Ui::from_toml(source, Size::new(200.0, 100.0));
    let probe = ui.document().find("probe").unwrap();
    assert_eq!(
        ui.resolved(probe).unwrap().style.width,
        spes_document::Dimension::Length(40.0)
    );
    assert_eq!(rgba(&ui, probe), [0, 0, 0, 0xff]);
    assert_eq!(ui.resolved(probe).unwrap().style.opacity, 1.0);
    assert_eq!(ui.resolved(probe).unwrap().style.border_width.top, 0.0);

    assert!(ui.set_color_scheme(ColorScheme::Dark));
    assert_eq!(rgba(&ui, probe), [0x11, 0x22, 0x33, 0xff]);
    assert!(ui.set_high_contrast(true));
    assert_eq!(ui.resolved(probe).unwrap().style.border_width.top, 3.0);
    ui.set_reduce_motion(true);
    assert_eq!(ui.resolved(probe).unwrap().style.opacity, 0.5);
    ui.set_reduce_motion(false);
    assert_eq!(ui.resolved(probe).unwrap().style.opacity, 1.0);

    ui.set_viewport(Size::new(100.0, 100.0));
    ui.update();
    assert_eq!(
        ui.resolved(probe).unwrap().style.width,
        spes_document::Dimension::Length(20.0)
    );
    assert!(ui.set_color_scheme(ColorScheme::Light));
    assert_eq!(rgba(&ui, probe), [0, 0, 0, 0xff]);
}
