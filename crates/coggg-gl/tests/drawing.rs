//! What drawings leave behind when the processor draws.

fn new(size: u32, w: Wishes) -> Context {
    Context::new(size, size, w)
}

include!("both/scenes.rs");
