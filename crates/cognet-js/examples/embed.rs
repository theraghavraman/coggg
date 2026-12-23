//! Put the engine in a program of your own: a function written in Rust, a
//! limit on time, and a value back.

use cognet_js::value::Value;
use cognet_js::vm::{Halt, Vm};
use std::time::{Duration, Instant};

fn main() {
    let mut vm = Vm::new();
    let global = vm.global;
    vm.add_fn(global, "double", 1, |vm, a| {
        let x = vm.arg(a, 0).num().unwrap_or(f64::NAN);
        Ok(Value::from(x * 2.0))
    });
    vm.limits.until = Some(Instant::now() + Duration::from_secs(2));
    for text in [
        "[1, 2, 3].map(double).join(' + ')",
        "null.x",
        "for (;;);",
    ] {
        match vm.run_script(text, "example.js") {
            Ok(v) => println!("{text}  =>  {}", vm.inspect(&v)),
            Err(Halt::Throw(e)) => println!("{text}  threw  {}", vm.inspect(&e)),
            Err(Halt::Stop) => println!("{text}  was stopped"),
        }
    }
}
