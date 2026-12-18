use spes_geometry::Size;
use spes_ui::{Ui, UiResources};

const FONT: &[u8] = include_bytes!("SpesFixture.ttf");

const DOCUMENT: &str = r##"
    [ui]
    width = 320
    height = 120
    direction = "column"
    align = "start"

    [[ui.children]]
    name = "label"
    text = "AA"
    font_family = "SpesAlias"
    font_size = 20
    color = "#ffffff"
"##;

#[test]
fn registered_font_relayouts_views_sharing_resources() {
    let resources = UiResources::shared();
    let mut first =
        Ui::from_toml_with_resources(resources.clone(), DOCUMENT, Size::new(320.0, 120.0));
    let mut second =
        Ui::from_toml_with_resources(resources.clone(), DOCUMENT, Size::new(320.0, 120.0));
    let first_label = first.document().find("label").unwrap();
    let second_label = second.document().find("label").unwrap();
    let before = first.rect(first_label).unwrap().size.width;
    assert!((before - 54.8).abs() > 1.0);
    let generation = first.generation();
    let families = first.register_font_as(FONT, "SpesAlias");
    assert_eq!(families, vec!["SpesAlias".to_string()]);
    assert!(first.generation() > generation);
    let width = first.rect(first_label).unwrap().size.width;
    assert!((width - 54.8).abs() < 0.5, "font width {width}");
    second.update();
    let shared_width = second.rect(second_label).unwrap().size.width;
    assert!(
        (shared_width - 54.8).abs() < 0.5,
        "shared width {shared_width}"
    );
    assert!(first.font_families().iter().any(|name| name == "SpesAlias"));
}
