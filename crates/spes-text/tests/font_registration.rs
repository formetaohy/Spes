use spes_text::{TextEditor, TextEngine, TextFormat};

const FONT: &[u8] = include_bytes!("SpesFixture.ttf");

fn format(family: &str) -> TextFormat {
    TextFormat {
        family: Some(family.to_string()),
        size: 20.0,
        ..TextFormat::default()
    }
}

#[test]
fn registers_fonts_invalidates_shape_cache_and_honors_family_override() {
    let mut engine = TextEngine::new();
    let alias = format("SpesAlias");
    let before = engine.shape("AA", &alias, None);
    let families = engine.register_font_as(FONT, "SpesAlias");
    assert_eq!(families, vec!["SpesAlias".to_string()]);
    assert!(
        engine
            .font_families()
            .iter()
            .any(|name| name == "SpesAlias")
    );
    let after = engine.shape("AA", &alias, None);
    assert!(
        (after.size.width - 54.8).abs() < 0.01,
        "aliased font width {} before {}",
        after.size.width,
        before.size.width
    );

    let registered = engine.register_font(FONT);
    assert!(
        registered.iter().any(|name| name == "SpesFixture"),
        "registered families {registered:?}"
    );
    let native = engine.shape("AA", &format("SpesFixture"), None);
    assert!(
        (native.size.width - 54.8).abs() < 0.01,
        "{}",
        native.size.width
    );
    let mixed = engine.shape("A A", &format("SpesFixture"), None);
    assert!(
        (mixed.size.width - 62.8).abs() < 0.01,
        "{}",
        mixed.size.width
    );
}

#[test]
fn registered_font_relayouts_editors() {
    let mut engine = TextEngine::new();
    let format = format("SpesAlias");
    let mut editor = TextEditor::new(&mut engine, "AA", &format, None);
    let before = editor.layout(&mut engine, "AA", &format, None);
    engine.register_font_as(FONT, "SpesAlias");
    let after = editor.layout(&mut engine, "AA", &format, None);
    assert!(
        (after.size.width - 54.8).abs() < 0.01,
        "editor width {} before {}",
        after.size.width,
        before.size.width
    );
}

#[test]
#[should_panic(expected = "font data describes a valid font")]
fn rejects_font_data_without_fonts() {
    let mut engine = TextEngine::new();
    engine.register_font([0u8; 16]);
}
