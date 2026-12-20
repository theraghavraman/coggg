//! Load a page headlessly and print its tree and an element explanation.
//! `cargo run -p cognet-browser --example dump -- cognet://demo/index.html winner`
use cognet_browser::{load_page, parse_address, Fetcher};
use cognet_engine::FontSet;

fn main() {
    let mut args = std::env::args().skip(1);
    let url = parse_address(&args.next().unwrap_or("cognet://demo/index.html".into())).unwrap();
    let id = args.next();
    let page = load_page(&Fetcher::new(), &url);
    println!(
        "final: {} title: {} redirects: {:?}",
        page.url, page.title, page.redirects
    );
    for l in &page.sheet_log {
        println!("sheet: {l}");
    }
    let fonts = FontSet::new();
    let r = page.styled.render(1000.0, &fonts);
    println!("height {} items {}", r.layout.height, r.display.items.len());
    if let Some(id) = id {
        let doc = &page.styled.doc;
        let node = doc
            .get_element_by_id(&id)
            .or_else(|| doc.find_first(&id))
            .expect("element");
        println!("{}", page.styled.explain(&r, node).unwrap().to_text());
    } else {
        println!("{}", page.styled.doc.dump());
    }
}
