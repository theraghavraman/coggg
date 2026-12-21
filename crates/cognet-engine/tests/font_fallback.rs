//! Font fallback (Cognet 0.8): characters the bundled faces lack come
//! from a system font when one has them.

use cognet_engine::text::{FontSet, FontSpec, TextMeasurer, BUNDLED_FACES};

const F: FontSpec = FontSpec {
    size: 16.0,
    bold: false,
    mono: false,
    italic: false,
};

#[test]
fn bundled_characters_use_bundled_faces() {
    let fonts = FontSet::new();
    for c in ['a', 'Ω', 'Ж', '→'] {
        assert!(fonts.face_id_for(&F, c) < BUNDLED_FACES, "{c}");
    }
    // Monospace falls back to the sans face before any system font.
    let mono = FontSpec { mono: true, ..F };
    assert_eq!(fonts.face_id_for(&mono, 'a'), 2);
}

#[test]
fn missing_characters_find_a_system_font_when_there_is_one() {
    let fonts = FontSet::new();
    let id = fonts.face_id_for(&F, '你');
    let found = id >= BUNDLED_FACES;
    if found {
        assert!(!fonts.fallback_names().is_empty());
        assert!(fonts.face_by_id(id).lookup_glyph_index('你') != 0);
        // A wide CJK glyph measures wider than a box would suggest zero.
        assert!(fonts.width("你好", &F) > 16.0);
    }
    // Asking again is answered from the cache, with the same face.
    assert_eq!(fonts.face_id_for(&F, '你'), id);
    // Mixed text measures each character with its own face.
    let mixed = fonts.width("a你", &F);
    assert!((mixed - fonts.width("a", &F) - fonts.width("你", &F)).abs() < 0.01);
}
