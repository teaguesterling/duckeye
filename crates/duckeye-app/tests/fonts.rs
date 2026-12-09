//! Every font the view's fonts.css loads is one duckeye_app::font serves, and the reverse.
#[test]
fn fonts_css_and_font_agree() {
    let css = include_str!("../view/fonts.css");
    let wanted: Vec<&str> = css.split("{ORIGIN}/fonts/").skip(1).map(|s| s.split(')').next().unwrap()).collect();
    assert!(!wanted.is_empty());
    for w in &wanted {
        assert!(duckeye_app::font(w).is_some_and(|b| b.starts_with(b"wOF2")), "fonts.css loads {w}, which font() does not serve");
    }
    for (name, _) in duckeye_app::FONTS {
        assert!(wanted.contains(name), "{name} is bundled but fonts.css never loads it");
    }
}
