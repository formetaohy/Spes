use spes_color::Color;
use spes_data::{Path, Value};
use spes_document::ColorScheme;
use spes_geometry::{Point, Rect, Size};
use spes_ui::Ui;

fn assert_color_close(actual: Color, expected: Color) {
    assert!(
        (actual.r - expected.r).abs() < 1e-3,
        "{actual:?} != {expected:?}"
    );
    assert!(
        (actual.g - expected.g).abs() < 1e-3,
        "{actual:?} != {expected:?}"
    );
    assert!(
        (actual.b - expected.b).abs() < 1e-3,
        "{actual:?} != {expected:?}"
    );
    assert!(
        (actual.a - expected.a).abs() < 1e-3,
        "{actual:?} != {expected:?}"
    );
}

#[test]
fn css_color_syntax_parses_theme_gradients_and_bindings() {
    let source = r##"
        [themes.light]
        accent = "oklch(62.8% 0.2577 29.23deg)"
        border = "color(display-p3 1 0 0)"
        mixed = "color-mix(in srgb, #ff0000, #0000ff)"

        [data]
        fill = "hsl(120deg 100% 50%)"

        [ui]
        width = "100%"
        height = "100%"

        [[ui.children]]
        name = "swatch"
        position = "absolute"
        left = 10
        top = 10
        width = 40
        height = 40
        background = "$accent"
        border_width = 2
        border_color = "$border"

        [[ui.children]]
        name = "gradient"
        position = "absolute"
        left = 60
        top = 10
        width = 40
        height = 40
        background = { from = "color-mix(in srgb, #ff0000 25%, #0000ff)", to = "#ffffff", direction = "horizontal" }

        [[ui.children]]
        name = "bound"
        position = "absolute"
        left = 110
        top = 10
        width = 40
        height = 40
        background = "{fill}"

        [[ui.children]]
        name = "token_mix"
        position = "absolute"
        left = 160
        top = 10
        width = 30
        height = 40
        background = "$mixed"
    "##;
    let mut ui = Ui::from_toml(source, Size::new(220.0, 80.0));
    let swatch = ui.document().find("swatch").unwrap();
    let gradient = ui.document().find("gradient").unwrap();
    let bound = ui.document().find("bound").unwrap();
    let token_mix = ui.document().find("token_mix").unwrap();

    let expected_accent = Color::parse("oklch(62.8% 0.2577 29.23deg)");
    let actual_accent = ui
        .resolved(swatch)
        .unwrap()
        .style
        .background
        .solid_color()
        .unwrap();
    assert!((actual_accent.r - expected_accent.r).abs() < 1e-5);
    assert!((actual_accent.b - expected_accent.b).abs() < 1e-5);

    let border = ui.resolved(swatch).unwrap().style.border_color.top;
    assert!(border.r > 1.0, "display-p3 red keeps wide-gamut components");

    let gradient_layers = ui
        .resolved(gradient)
        .unwrap()
        .style
        .background
        .layers()
        .to_vec();
    let gradient_stops = match gradient_layers.as_slice() {
        [spes_document::BackgroundLayer::Gradient(gradient)] => gradient.stops.clone(),
        other => panic!("a gradient background resolves, found {other:?}"),
    };
    let expected_mixed = Color::parse("color-mix(in srgb, #ff0000 25%, #0000ff)");
    let actual_mixed = gradient_stops[0].color;
    assert!((actual_mixed.r - expected_mixed.r).abs() < 1e-5);
    assert!((actual_mixed.b - expected_mixed.b).abs() < 1e-5);
    let token_mixed = ui
        .resolved(token_mix)
        .unwrap()
        .style
        .background
        .solid_color()
        .unwrap();
    let expected_half = Color::parse("color-mix(in srgb, #ff0000 50%, #0000ff)");
    assert!((token_mixed.r - expected_half.r).abs() < 1e-5);
    assert!((token_mixed.b - expected_half.b).abs() < 1e-5);

    let expected_bound = Color::parse("hsl(120deg 100% 50%)");
    assert_eq!(
        ui.resolved(bound).unwrap().style.background.solid_color(),
        Some(expected_bound)
    );
    ui.store_mut()
        .set(&Path::parse("fill"), Value::Text("red".to_string()));
    ui.update();
    assert_eq!(
        ui.resolved(bound).unwrap().style.background.solid_color(),
        Some(Color::linear(1.0, 0.0, 0.0, 1.0))
    );
}

#[test]
fn grid_template_areas_bind_and_reposition_named_items() {
    let source = r##"
        [data]
        cell = "main"
        areas = ["header header", "sidebar main"]

        [ui]
        name = "root"
        width = 320
        height = 200
        display = "grid"
        grid_template_columns = ["100", "1fr"]
        grid_template_rows = ["40", "1fr"]
        grid_template_areas = "{areas}"

        [[ui.children]]
        name = "fixed"
        grid_area = "sidebar"

        [[ui.children]]
        name = "panel"
        grid_area = "{cell}"
    "##;
    let mut ui = Ui::from_toml(source, Size::new(320.0, 200.0));
    let fixed = ui.document().find("fixed").unwrap();
    let panel = ui.document().find("panel").unwrap();
    assert_eq!(
        ui.rect(fixed).copied(),
        Some(Rect::new(0.0, 40.0, 100.0, 160.0))
    );
    assert_eq!(
        ui.rect(panel).copied(),
        Some(Rect::new(100.0, 40.0, 220.0, 160.0))
    );

    ui.store_mut()
        .set(&Path::parse("cell"), Value::Text("header".to_string()));
    ui.update();
    assert_eq!(
        ui.rect(panel).copied(),
        Some(Rect::new(0.0, 0.0, 320.0, 40.0))
    );
}

#[test]
fn light_dark_rec2100_and_color_mix_missing_components_resolve_in_ui() {
    let source = r##"
        [theme]
        accent = "light-dark(#ff0000, #0000ff)"

        [ui]
        width = 240
        height = 120
        background = "light-dark(#ffffff, #000000)"

        [[ui.children]]
        name = "accent"
        position = "absolute"
        left = 10
        top = 10
        width = 30
        height = 30
        background = "$accent"

        [[ui.children]]
        name = "label"
        position = "absolute"
        left = 50
        top = 10
        width = 60
        height = 30
        text = "Theme"
        color = "light-dark(#112233, #aabbcc)"

        [[ui.children]]
        name = "hdr"
        position = "absolute"
        left = 120
        top = 10
        width = 30
        height = 30
        background = "color(rec2100-pq 0.58069 0.58069 0.58069)"

        [[ui.children]]
        name = "rec2100_red"
        position = "absolute"
        left = 160
        top = 10
        width = 30
        height = 30
        background = "color(rec2100-linear 1 0 0)"

        [[ui.children]]
        name = "missing"
        position = "absolute"
        left = 10
        top = 60
        width = 30
        height = 30
        background = "color-mix(in srgb, rgb(none 255 0), rgb(255 none 0))"
    "##;
    let mut ui = Ui::from_toml(source, Size::new(240.0, 120.0));
    let accent = ui.document().find("accent").unwrap();
    let label = ui.document().find("label").unwrap();
    let hdr = ui.document().find("hdr").unwrap();
    let rec2100_red = ui.document().find("rec2100_red").unwrap();
    let missing = ui.document().find("missing").unwrap();
    let root = ui.document().root();
    let solid = |ui: &Ui, id| {
        ui.resolved(id)
            .unwrap()
            .style
            .background
            .solid_color()
            .unwrap()
    };
    assert_color_close(solid(&ui, root), Color::WHITE);
    assert_color_close(solid(&ui, accent), Color::parse("red"));
    assert_color_close(
        ui.resolved(label).unwrap().style.text.color,
        Color::parse("#112233"),
    );
    assert_color_close(solid(&ui, hdr), Color::WHITE);
    assert!(solid(&ui, rec2100_red).r > 1.5);
    assert_color_close(solid(&ui, missing), Color::srgb(1.0, 1.0, 0.0, 1.0));
    assert!(ui.set_color_scheme(ColorScheme::Dark));
    assert_color_close(solid(&ui, root), Color::parse("black"));
    assert_color_close(solid(&ui, accent), Color::parse("blue"));
    assert_color_close(
        ui.resolved(label).unwrap().style.text.color,
        Color::parse("#aabbcc"),
    );
    assert!(ui.set_color_scheme(ColorScheme::Light));
    assert_color_close(solid(&ui, accent), Color::parse("red"));
}

#[test]
fn field_sizing_content_tracks_value_changes() {
    let source = r##"
        [data]
        value = "Hi"

        [ui]
        name = "root"
        width = 300
        height = 160
        direction = "column"
        align = "start"

        [[ui.children]]
        name = "fixed"
        role = "text_input"
        text = "{value}"
        width = 160
        height = 24
        font_size = 16

        [[ui.children]]
        name = "field"
        role = "text_input"
        text = "{value}"
        field_sizing = "content"
        font_size = 16

        [[ui.children]]
        name = "placeholder"
        role = "text_input"
        text = "{value}"
        placeholder = "A wide placeholder"
        field_sizing = "content"
        font_size = 16
    "##;
    let mut ui = Ui::from_toml(source, Size::new(300.0, 160.0));
    let fixed = ui.document().find("fixed").unwrap();
    let field = ui.document().find("field").unwrap();
    let placeholder = ui.document().find("placeholder").unwrap();
    let initial = ui.rect(field).unwrap().size.width;
    assert!(initial > 0.0);
    assert_eq!(ui.rect(fixed).unwrap().size.width, 160.0);
    ui.store_mut().set(
        &Path::parse("value"),
        Value::Text("A much longer value".into()),
    );
    ui.update();
    let grown = ui.rect(field).unwrap().size.width;
    assert!(grown > initial + 20.0, "{initial} -> {grown}");
    assert_eq!(ui.rect(fixed).unwrap().size.width, 160.0);
    assert!(ui.rect(placeholder).unwrap().size.width >= grown);
}

#[test]
fn starting_style_and_discrete_transitions_animate_entry_and_exit() {
    let source = r##"
        [data]
        open = true
        opacity = 1.0

        [ui]
        width = 220
        height = 120

        [[ui.children]]
        name = "panel"
        position = "absolute"
        left = 10
        top = 10
        width = 80
        height = 40
        background = "#ff0000"
        visible = "{open}"
        opacity = "{opacity}"
        transition = { duration_ms = 100, easing = "linear", allow_discrete = true }
        starting_style = { opacity = 0.0, translate_y = 10.0 }
    "##;
    let mut ui = Ui::from_toml(source, Size::new(220.0, 120.0));
    let panel = ui.document().find("panel").unwrap();
    assert!(ui.rect(panel).unwrap().size.width > 0.0);
    assert!(ui.is_animating());
    assert!(ui.resolved(panel).unwrap().style.opacity < 0.05);
    assert!(ui.resolved(panel).unwrap().style.translate_y > 9.0);
    ui.advance(0.05);
    let mid_entry = ui.resolved(panel).unwrap().style.clone();
    assert!(
        mid_entry.opacity > 0.4 && mid_entry.opacity < 0.6,
        "{}",
        mid_entry.opacity
    );
    assert!(mid_entry.translate_y > 4.0 && mid_entry.translate_y < 6.0);
    ui.advance(0.06);
    assert!(!ui.is_animating());
    assert!((ui.resolved(panel).unwrap().style.opacity - 1.0).abs() < 1e-4);
    assert!(ui.resolved(panel).unwrap().style.translate_y.abs() < 1e-4);

    ui.store_mut().set(&Path::parse("open"), Value::Bool(false));
    ui.store_mut()
        .set(&Path::parse("opacity"), Value::Float(0.0));
    ui.update();
    assert!(ui.is_animating());
    assert!(ui.resolved(panel).unwrap().visible);
    assert!(ui.rect(panel).unwrap().size.width > 0.0);
    ui.advance(0.05);
    let mid_exit = ui.resolved(panel).unwrap().style.opacity;
    assert!(mid_exit > 0.4 && mid_exit < 0.6, "{mid_exit}");
    assert!(ui.resolved(panel).unwrap().visible);
    ui.advance(0.06);
    assert!(!ui.is_animating());
    assert!(!ui.resolved(panel).unwrap().visible);
    assert!(ui.rect(panel).unwrap().size.width.abs() < 1e-4);

    ui.store_mut().set(&Path::parse("open"), Value::Bool(true));
    ui.store_mut()
        .set(&Path::parse("opacity"), Value::Float(1.0));
    ui.update();
    assert!(ui.is_animating());
    assert!(ui.resolved(panel).unwrap().visible);
    ui.advance(0.12);
    assert!(!ui.is_animating());
    assert!((ui.resolved(panel).unwrap().style.opacity - 1.0).abs() < 1e-4);

    ui.set_reduce_motion(true);
    ui.store_mut().set(&Path::parse("open"), Value::Bool(false));
    ui.store_mut()
        .set(&Path::parse("opacity"), Value::Float(0.0));
    ui.update();
    assert!(!ui.is_animating());
    assert!(!ui.resolved(panel).unwrap().visible);
}

#[test]
fn view_transitions_crossfade_snapshots_and_morph_named_nodes() {
    let source = r##"
        [view_transition]
        duration_ms = 100
        easing = "linear"

        [data]
        left = 10

        [ui]
        width = 220
        height = 120
        background = "#000000"

        [[ui.children]]
        name = "card"
        position = "absolute"
        left = "{left}"
        top = 10
        width = 40
        height = 20
        background = "#ff0000"
        view_transition_name = "card"

        [[ui.children]]
        name = "other"
        position = "absolute"
        left = 140
        top = 10
        width = 40
        height = 20
        background = "#00ff00"
    "##;
    let mut ui = Ui::from_toml(source, Size::new(220.0, 120.0));
    let card = ui.document().find("card").unwrap();
    assert_eq!(ui.rect(card).unwrap().origin.x, 10.0);
    let initial_instances = ui.scene().instances().len();
    assert!(ui.start_view_transition());
    ui.store_mut().set(&Path::parse("left"), Value::Int(110));
    ui.update();
    assert!(ui.view_transition_active());
    assert_eq!(ui.view_transition_progress(), Some(0.0));
    assert!((ui.rect(card).unwrap().origin.x - 10.0).abs() < 0.01);
    assert!(ui.advance(0.05));
    assert!(ui.scene().instances().len() > initial_instances);
    let progress = ui.view_transition_progress().unwrap();
    assert!((progress - 0.5).abs() < 0.05, "{progress}");
    let mid_x = ui.rect(card).unwrap().origin.x;
    assert!((mid_x - 60.0).abs() < 8.0, "{mid_x}");
    ui.advance(0.06);
    assert!(!ui.view_transition_active());
    assert_eq!(ui.view_transition_progress(), None);
    assert!((ui.rect(card).unwrap().origin.x - 110.0).abs() < 0.01);

    let mut reduced = Ui::from_toml(source, Size::new(220.0, 120.0));
    reduced.set_reduce_motion(true);
    let reduced_card = reduced.document().find("card").unwrap();
    assert!(reduced.start_view_transition());
    reduced
        .store_mut()
        .set(&Path::parse("left"), Value::Int(110));
    reduced.update();
    assert!(!reduced.view_transition_active());
    assert!((reduced.rect(reduced_card).unwrap().origin.x - 110.0).abs() < 0.01);
}

#[test]
fn contrast_color_repeating_gradients_and_text_wrap_resolve_in_ui() {
    let source = r##"
        [ui]
        name = "root"
        width = 220
        height = 120
        background = { kind = "repeating_linear", direction = "horizontal", stops = [
            { position = 0.0, color = "#ff0000" },
            { position = 0.25, color = "#0000ff" },
        ] }

        [[ui.children]]
        name = "adaptive"
        position = "absolute"
        left = 10
        top = 10
        width = 60
        height = 20
        color = "contrast-color(light-dark(#ffffff, #000000))"

        [[ui.children]]
        name = "balanced"
        position = "absolute"
        left = 10
        top = 40
        width = 100
        height = 20
        text = "balanced heading words wrap evenly"
        wrap = "balance"

        [[ui.children]]
        name = "pretty"
        position = "absolute"
        left = 10
        top = 70
        width = 100
        height = 20
        text = "a long paragraph with words"
        wrap = "pretty"
    "##;
    let mut ui = Ui::from_toml(source, Size::new(220.0, 120.0));
    let root = ui.document().root();
    let adaptive = ui.document().find("adaptive").unwrap();
    let balanced = ui.document().find("balanced").unwrap();
    let pretty = ui.document().find("pretty").unwrap();
    let layers = ui
        .resolved(root)
        .unwrap()
        .style
        .background
        .layers()
        .to_vec();
    let gradient = match layers.as_slice() {
        [spes_document::BackgroundLayer::Gradient(gradient)] => gradient.clone(),
        other => panic!("expected one repeating gradient, found {other:?}"),
    };
    assert!(gradient.repeating);
    assert_eq!(
        gradient.kind,
        spes_document::GradientKind::Linear(spes_document::GradientDirection::Horizontal)
    );
    assert!(
        ui.scene()
            .gradients()
            .iter()
            .any(|gradient| gradient.repeating == 1)
    );
    assert_eq!(
        ui.resolved(adaptive).unwrap().style.text.color,
        Color::BLACK
    );
    assert!(ui.set_color_scheme(ColorScheme::Dark));
    assert_eq!(
        ui.resolved(adaptive).unwrap().style.text.color,
        Color::WHITE
    );
    assert_eq!(
        ui.resolved(balanced).unwrap().style.text.wrap,
        spes_document::TextWrap::Balance
    );
    assert_eq!(
        ui.resolved(pretty).unwrap().style.text.wrap,
        spes_document::TextWrap::Pretty
    );
}

#[test]
fn grid_repeat_supports_fixed_and_auto_repetition() {
    let source = r##"
        [data]
        fit_width = 500

        [ui]
        name = "root"
        width = 620
        height = 400
        direction = "column"
        align = "start"

        [[ui.children]]
        name = "fixed"
        width = 320
        height = 60
        display = "grid"
        grid_template_columns = ["repeat(3, 1fr)"]
        column_gap = 10

        [[ui.children.children]]
        name = "f1"
        height = 20
        [[ui.children.children]]
        name = "f2"
        height = 20
        [[ui.children.children]]
        name = "f3"
        height = 20

        [[ui.children]]
        name = "fill"
        width = 500
        height = 60
        display = "grid"
        grid_template_columns = ["repeat(auto-fill, minmax(100px, 1fr))"]

        [[ui.children.children]]
        name = "fill1"
        height = 20
        [[ui.children.children]]
        name = "fill2"
        height = 20

        [[ui.children]]
        name = "fit"
        width = "{fit_width}"
        height = 60
        display = "grid"
        grid_template_columns = ["repeat(auto-fit, minmax(100px, 1fr))"]

        [[ui.children.children]]
        name = "fit1"
        height = 20
        [[ui.children.children]]
        name = "fit2"
        height = 20
    "##;
    let mut ui = Ui::from_toml(source, Size::new(620.0, 400.0));
    let find = |ui: &Ui, name: &str| ui.document().find(name).unwrap();
    let f1 = find(&ui, "f1");
    let f2 = find(&ui, "f2");
    let f3 = find(&ui, "f3");
    assert!((ui.rect(f1).unwrap().size.width - 100.0).abs() < 0.01);
    assert!((ui.rect(f2).unwrap().origin.x - 110.0).abs() < 0.01);
    assert!((ui.rect(f2).unwrap().size.width - 100.0).abs() < 0.01);
    assert!((ui.rect(f3).unwrap().origin.x - 220.0).abs() < 0.01);
    let fill1 = find(&ui, "fill1");
    let fill2 = find(&ui, "fill2");
    assert!((ui.rect(fill1).unwrap().size.width - 100.0).abs() < 0.01);
    assert!((ui.rect(fill2).unwrap().origin.x - 100.0).abs() < 0.01);
    let fit1 = find(&ui, "fit1");
    let fit2 = find(&ui, "fit2");
    assert!((ui.rect(fit1).unwrap().size.width - 250.0).abs() < 0.01);
    assert!((ui.rect(fit2).unwrap().origin.x - 250.0).abs() < 0.01);
    ui.store_mut()
        .set(&Path::parse("fit_width"), Value::Int(300));
    ui.update();
    assert!((ui.rect(fit1).unwrap().size.width - 150.0).abs() < 0.01);
    assert!((ui.rect(fit2).unwrap().origin.x - 150.0).abs() < 0.01);
}

#[test]
fn scroll_state_queries_react_to_sticky_scrollable_and_snapped_states() {
    let source = r##"
        [queries.stuck_top]
        container = "header"
        stuck = "top"

        [queries.scrollable_bottom]
        container = "viewport"
        scrollable = "bottom"

        [queries.snapped_y]
        container = "viewport"
        snapped = "y"

        [ui]
        name = "root"
        width = 200
        height = 100

        [[ui.children]]
        name = "viewport"
        width = 200
        height = 100
        direction = "column"
        overflow = "scroll"
        scroll_snap_type = "y mandatory"

        [[ui.children.children]]
        name = "header"
        width = 200
        height = 20
        flex_shrink = 0
        position = "sticky"
        top = 0
        background = "#ff0000"

        [ui.children.children.variants.stuck_top]
        background = "#00ff00"

        [[ui.children.children]]
        name = "content"
        width = 200
        height = 300
        flex_shrink = 0
        background = "#0000ff"
        scroll_snap_align = "start"

        [ui.children.children.variants.snapped_y]
        background = "#ffff00"

        [[ui.children.children]]
        name = "indicator"
        position = "fixed"
        left = 0
        top = 0
        width = 10
        height = 10
        background = "#000000"

        [ui.children.children.variants.scrollable_bottom]
        background = "#00ffff"
    "##;
    let mut ui = Ui::from_toml(source, Size::new(200.0, 100.0));
    let find = |ui: &Ui, name: &str| ui.document().find(name).unwrap();
    let viewport = find(&ui, "viewport");
    let header = find(&ui, "header");
    let content = find(&ui, "content");
    let indicator = find(&ui, "indicator");
    assert_eq!(ui.scroll_limit(viewport).unwrap().height, 220.0);
    assert_eq!(ui.rect(content).unwrap().origin.y, 20.0);
    let color = |ui: &Ui, id| {
        ui.resolved(id)
            .unwrap()
            .style
            .background
            .solid_color()
            .unwrap()
    };
    assert_eq!(color(&ui, header), Color::parse("#ff0000"));
    assert_eq!(color(&ui, content), Color::parse("#0000ff"));
    assert_eq!(color(&ui, indicator), Color::parse("#00ffff"));
    assert!(ui.scroll_to(viewport, Point::new(0.0, 30.0)));
    assert_eq!(color(&ui, header), Color::parse("#00ff00"));
    assert_eq!(color(&ui, content), Color::parse("#0000ff"));
    assert_eq!(color(&ui, indicator), Color::parse("#00ffff"));
    assert!(ui.scroll_to(viewport, Point::new(0.0, 220.0)));
    assert_eq!(color(&ui, header), Color::parse("#00ff00"));
    assert_eq!(color(&ui, indicator), Color::parse("#000000"));
    assert!(ui.scroll_to(viewport, Point::new(0.0, 20.0)));
    assert_eq!(color(&ui, header), Color::parse("#00ff00"));
    assert_eq!(color(&ui, content), Color::parse("#ffff00"));
    assert_eq!(color(&ui, indicator), Color::parse("#00ffff"));
    assert!(ui.scroll_to(viewport, Point::ZERO));
    assert_eq!(color(&ui, header), Color::parse("#ff0000"));
    assert_eq!(color(&ui, content), Color::parse("#0000ff"));
}

#[test]
fn anchor_functions_zoom_corner_shapes_and_clip_shapes_apply() {
    let source = r##"
        [ui]
        name = "root"
        width = "100%"
        height = "100%"

        [[ui.children]]
        name = "trigger"
        position = "absolute"
        left = 100
        top = 50
        width = 80
        height = 30
        anchor_name = "--trigger"

        [[ui.children]]
        name = "menu"
        position = "absolute"
        position_anchor = "--trigger"
        top = "anchor(bottom)"
        left = "anchor(left)"
        width = "anchor-size(--trigger width)"
        height = 40

        [[ui.children]]
        name = "fallback"
        position = "absolute"
        top = "anchor(--missing bottom, 12px)"
        left = "anchor(--missing left, 10%)"
        width = 30
        height = 20

        [[ui.children]]
        name = "zoomed"
        width = 100
        height = 50
        zoom = 2
        padding = 5
        direction = "column"

        [[ui.children.children]]
        name = "zchild"
        width = 40
        height = 20

        [[ui.children]]
        name = "clipped"
        position = "absolute"
        left = 200
        top = 150
        width = 100
        height = 100
        pointer = true
        clip_path = "circle(50% at 50% 50%)"
        radius = 30
        corner_shape = "bevel"
    "##;
    let mut ui = Ui::from_toml(source, Size::new(400.0, 300.0));
    let find = |ui: &Ui, name: &str| ui.document().find(name).unwrap();
    let menu = find(&ui, "menu");
    let rect = *ui.rect(menu).unwrap();
    assert!((rect.origin.x - 100.0).abs() < 0.01, "{rect:?}");
    assert!((rect.origin.y - 80.0).abs() < 0.01, "{rect:?}");
    assert!((rect.size.width - 80.0).abs() < 0.01, "{rect:?}");
    assert!((rect.size.height - 40.0).abs() < 0.01, "{rect:?}");
    let fallback = find(&ui, "fallback");
    let rect = *ui.rect(fallback).unwrap();
    assert!((rect.origin.x - 40.0).abs() < 0.01, "{rect:?}");
    assert!((rect.origin.y - 12.0).abs() < 0.01, "{rect:?}");
    let zoomed = find(&ui, "zoomed");
    let rect = *ui.rect(zoomed).unwrap();
    assert!((rect.size.width - 200.0).abs() < 0.01, "{rect:?}");
    assert!((rect.size.height - 100.0).abs() < 0.01, "{rect:?}");
    let zchild = find(&ui, "zchild");
    let rect = *ui.rect(zchild).unwrap();
    assert!((rect.size.width - 80.0).abs() < 0.01, "{rect:?}");
    assert!((rect.size.height - 40.0).abs() < 0.01, "{rect:?}");
    let clipped = find(&ui, "clipped");
    let resolved = ui.resolved(clipped).unwrap();
    let rect = *ui.rect(clipped).unwrap();
    assert!(
        resolved
            .style
            .contains_clip_path(rect, Point::new(250.0, 200.0))
    );
    assert!(
        !resolved
            .style
            .contains_clip_path(rect, Point::new(205.0, 155.0))
    );
    assert!(
        !resolved
            .style
            .contains_shape(rect, Point::new(205.0, 155.0))
    );
    assert!(
        resolved
            .style
            .contains_shape(rect, Point::new(250.0, 200.0))
    );
    assert_eq!(ui.hit_test(Point::new(250.0, 200.0)), Some(clipped));
}

#[test]
fn zoom_transitions_scale_layout_and_descendants() {
    let source = r##"
        [data]
        factor = 1.0

        [ui]
        name = "root"
        width = "100%"
        height = "100%"

        [[ui.children]]
        name = "zoomed"
        width = 100
        height = 50
        zoom = "{factor}"
        direction = "column"
        transition = { duration_ms = 100 }

        [[ui.children.children]]
        name = "child"
        width = 40
        height = 20
    "##;
    let mut ui = Ui::from_toml(source, Size::new(400.0, 300.0));
    let zoomed = ui.document().find("zoomed").unwrap();
    let child = ui.document().find("child").unwrap();
    assert!((ui.rect(zoomed).unwrap().size.width - 100.0).abs() < 0.01);
    ui.store_mut()
        .set(&Path::parse("factor"), Value::Float(2.0));
    ui.update();
    assert!(ui.is_animating());
    assert!((ui.rect(zoomed).unwrap().size.width - 100.0).abs() < 0.01);
    assert!(ui.advance(0.05));
    let width = ui.rect(zoomed).unwrap().size.width;
    assert!(width > 110.0 && width < 190.0, "mid zoom width {width}");
    let child_width = ui.rect(child).unwrap().size.width;
    assert!(
        (child_width - width * 0.4).abs() < 0.01,
        "child follows zoom: {child_width} vs {width}"
    );
    ui.advance(0.2);
    assert!((ui.rect(zoomed).unwrap().size.width - 200.0).abs() < 0.01);
    assert!((ui.rect(child).unwrap().size.width - 80.0).abs() < 0.01);
    ui.set_reduce_motion(true);
    ui.store_mut()
        .set(&Path::parse("factor"), Value::Float(1.0));
    ui.update();
    assert!((ui.rect(zoomed).unwrap().size.width - 100.0).abs() < 0.01);
    assert!((ui.rect(child).unwrap().size.width - 40.0).abs() < 0.01);
}

#[test]
fn typography_wrapping_and_shape_math_extend_style_parsing() {
    let source = r##"
        [ui]
        name = "root"
        width = 300
        height = 220
        direction = "column"
        align = "start"
        gap = 4

        [[ui.children]]
        name = "styled"
        width = 160
        height = 50
        text = "full-width small-kana wrapping indentation example"
        font_size = 16
        text_transform = "uppercase full-width"
        text_indent = "12px hanging"
        wrap = "word"
        overflow_wrap = "anywhere"
        word_break = "normal"
        line_break = "loose"

        [[ui.children]]
        name = "shape_probe"
        position = "absolute"
        left = 20
        top = 120
        width = 200
        height = 100
        pointer = true
        clip_path = "shape(from calc(10px + 10%) 0, curve by calc(80% - 10px) 0 with 50% -50% from start / 50% 0 from origin, close)"
    "##;
    let ui = Ui::from_toml(source, Size::new(300.0, 220.0));
    let find = |ui: &Ui, name: &str| ui.document().find(name).unwrap();
    let styled = find(&ui, "styled");
    let resolved = ui.resolved(styled).unwrap();
    assert!(resolved.style.text.transform.uppercase());
    assert!(resolved.style.text.transform.full_width());
    assert!(!resolved.style.text.transform.full_size_kana());
    assert_eq!(resolved.style.text.indent.amount.components(), (12.0, 0.0));
    assert!(resolved.style.text.indent.hanging);
    assert_eq!(
        resolved.style.text.overflow_wrap,
        spes_document::OverflowWrap::Anywhere
    );
    assert_eq!(
        resolved.style.text.word_break,
        spes_document::WordBreak::Normal
    );
    assert_eq!(
        resolved.style.text.line_break,
        spes_document::LineBreak::Loose
    );
    let shape_probe = find(&ui, "shape_probe");
    let resolved = ui.resolved(shape_probe).unwrap();
    let rect = *ui.rect(shape_probe).unwrap();
    let path = resolved
        .style
        .resolved_clip_path(rect)
        .expect("the shape clip resolves");
    let bounds = path.bounds();
    assert!((bounds.origin.x - 30.0).abs() < 0.1, "{bounds:?}");
    assert!((bounds.right() - 180.0).abs() < 0.1, "{bounds:?}");
    assert!(bounds.origin.y < -1.0, "{bounds:?}");
}

#[test]
fn position_area_fallbacks_margins_and_anchor_scope_layout() {
    let source = r##"
        [ui]
        name = "root"
        width = 400
        height = 300

        [[ui.children]]
        name = "trigger"
        position = "absolute"
        left = 160
        top = 20
        width = 80
        height = 30
        anchor_name = "--trigger"

        [[ui.children]]
        name = "menu"
        position = "absolute"
        position_anchor = "--trigger"
        position_area = "top"
        margin = { bottom = 8 }
        position_try_fallbacks = "flip-block"
        width = 100
        height = 40

        [[ui.children]]
        name = "menu_right"
        position = "absolute"
        position_anchor = "--trigger"
        position_area = "bottom span-right"
        margin = { top = 4 }
        width = 80
        height = 30

        [[ui.children]]
        name = "menu_centered"
        position = "absolute"
        position_anchor = "--trigger"
        position_area = "bottom center"
        width = "100%"
        height = 10

        [[ui.children]]
        name = "margin_anchor"
        position = "absolute"
        left = 0
        top = 0
        width = 30
        height = 20
        margin = { top = "anchor(--trigger bottom)" }

        [[ui.children]]
        name = "panel_a"
        position = "absolute"
        left = 0
        top = 150
        width = 180
        height = 100
        anchor_scope = "--item"

        [[ui.children.children]]
        name = "trigger_a"
        position = "absolute"
        left = 20
        top = 10
        width = 60
        height = 20
        anchor_name = "--item"

        [[ui.children.children]]
        name = "menu_a"
        position = "absolute"
        position_anchor = "--item"
        position_area = "bottom"
        width = 40
        height = 20

        [[ui.children]]
        name = "panel_b"
        position = "absolute"
        left = 200
        top = 150
        width = 180
        height = 100
        anchor_scope = "--item"

        [[ui.children.children]]
        name = "trigger_b"
        position = "absolute"
        left = 20
        top = 10
        width = 60
        height = 20
        anchor_name = "--item"

        [[ui.children.children]]
        name = "menu_b"
        position = "absolute"
        position_anchor = "--item"
        position_area = "bottom"
        width = 40
        height = 20
    "##;
    let ui = Ui::from_toml(source, Size::new(400.0, 300.0));
    let find = |name: &str| ui.document().find(name).unwrap();
    let menu = *ui.rect(find("menu")).unwrap();
    assert!((menu.origin.x - 150.0).abs() < 0.01, "{menu:?}");
    assert!((menu.origin.y - 58.0).abs() < 0.01, "{menu:?}");
    assert!((menu.size.width - 100.0).abs() < 0.01, "{menu:?}");
    assert!((menu.size.height - 40.0).abs() < 0.01, "{menu:?}");
    let menu_right = *ui.rect(find("menu_right")).unwrap();
    assert!((menu_right.origin.x - 160.0).abs() < 0.01, "{menu_right:?}");
    assert!((menu_right.origin.y - 54.0).abs() < 0.01, "{menu_right:?}");
    assert!(
        (menu_right.size.width - 80.0).abs() < 0.01,
        "{menu_right:?}"
    );
    assert!(
        (menu_right.size.height - 30.0).abs() < 0.01,
        "{menu_right:?}"
    );
    let menu_centered = *ui.rect(find("menu_centered")).unwrap();
    assert!(
        (menu_centered.origin.x - 160.0).abs() < 0.01,
        "{menu_centered:?}"
    );
    assert!(
        (menu_centered.origin.y - 50.0).abs() < 0.01,
        "{menu_centered:?}"
    );
    assert!(
        (menu_centered.size.width - 80.0).abs() < 0.01,
        "{menu_centered:?}"
    );
    assert!(
        (menu_centered.size.height - 10.0).abs() < 0.01,
        "{menu_centered:?}"
    );
    let margin_anchor = *ui.rect(find("margin_anchor")).unwrap();
    assert!(
        (margin_anchor.origin.x - 0.0).abs() < 0.01,
        "{margin_anchor:?}"
    );
    assert!(
        (margin_anchor.origin.y - 50.0).abs() < 0.01,
        "{margin_anchor:?}"
    );
    let menu_a = *ui.rect(find("menu_a")).unwrap();
    let menu_b = *ui.rect(find("menu_b")).unwrap();
    assert!((menu_a.origin.x - 30.0).abs() < 0.01, "{menu_a:?}");
    assert!((menu_a.origin.y - 180.0).abs() < 0.01, "{menu_a:?}");
    assert!((menu_b.origin.x - 230.0).abs() < 0.01, "{menu_b:?}");
    assert!((menu_b.origin.y - 180.0).abs() < 0.01, "{menu_b:?}");
}

#[test]
fn position_try_order_sorts_fallbacks_by_available_space() {
    let source = r##"
        [ui]
        name = "root"
        width = 400
        height = 300

        [[ui.children]]
        name = "trigger"
        position = "absolute"
        left = 100
        top = 10
        width = 60
        height = 20
        anchor_name = "--t2"

        [[ui.children]]
        name = "normal_menu"
        position = "absolute"
        position_anchor = "--t2"
        position_area = "top"
        position_try_fallbacks = "left, bottom"
        width = 30
        height = 30

        [[ui.children]]
        name = "wide_menu"
        position = "absolute"
        position_anchor = "--t2"
        position_area = "top"
        position_try = "most-width left, bottom"
        width = 30
        height = 30
    "##;
    let ui = Ui::from_toml(source, Size::new(400.0, 300.0));
    let find = |name: &str| ui.document().find(name).unwrap();
    let normal = *ui.rect(find("normal_menu")).unwrap();
    assert!((normal.origin.x - 70.0).abs() < 0.01, "{normal:?}");
    assert!((normal.origin.y - 5.0).abs() < 0.01, "{normal:?}");
    let wide = *ui.rect(find("wide_menu")).unwrap();
    assert!((wide.origin.x - 115.0).abs() < 0.01, "{wide:?}");
    assert!((wide.origin.y - 30.0).abs() < 0.01, "{wide:?}");
}
