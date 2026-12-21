//! The start page shows the version being built, so it can't go stale.

#[test]
fn start_page_shows_the_cargo_version() {
    let page = include_str!("../../../demo/index.html");
    let label = format!(
        r#"<span class="version">v{}</span>"#,
        env!("CARGO_PKG_VERSION")
    );
    assert!(
        page.contains(&label),
        "demo/index.html should show {label}; update it when the version changes"
    );
}
