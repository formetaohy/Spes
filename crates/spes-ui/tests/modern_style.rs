use spes_color::Color;
use spes_data::{Path, Value};
use spes_geometry::{Rect, Size};
use spes_ui::Ui;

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
