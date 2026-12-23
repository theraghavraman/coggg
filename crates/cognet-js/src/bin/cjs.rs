//! Run JavaScript, TypeScript and WebAssembly from the command line.

use cognet_js::cli::{describe, Files};
use cognet_js::vm::{Halt, Vm};
use std::io::{BufRead, Write};

#[cfg(feature = "jit")]
#[global_allocator]
static MEMORY: cognet_js::alloc::Quick = cognet_js::alloc::Quick;

const HELP: &str = "Cognet JS

  cjs FILE [ARGUMENTS]   run a file (.js, .mjs, .ts, .mts, .wasm)
  cjs -e TEXT            run some text and show its value
  cjs                    ask for lines and run each

  --module   the file is a module, whatever its name
  --time     say how long it took
  --no-jit   interpret everything: no machine code
";

fn main() {
    let r = std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(run)
        .map(|t| t.join());
    std::process::exit(match r {
        Ok(Ok(code)) => code,
        _ => 70,
    });
}

fn run() -> i32 {
    cognet_js::stack::set_room(240 << 20);
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut flag = |name: &str| {
        let i = args
            .iter()
            .take_while(|a| a.starts_with("--"))
            .position(|a| a == name);
        i.map(|i| args.remove(i)).is_some()
    };
    let interpret = flag("--no-jit");
    if flag("--help") {
        print!("{HELP}");
        return 0;
    }
    if flag("--version") {
        println!("{}", env!("CARGO_PKG_VERSION"));
        return 0;
    }
    let (module, time) = (flag("--module"), flag("--time"));
    let start = std::time::Instant::now();
    let mut vm = Vm::new();
    vm.set_host(Box::new(Files::default()));
    if interpret {
        vm.jit.turn_off();
    }
    let code = match args.first().map(String::as_str) {
        None => talk(&mut vm),
        Some("-e") => {
            let text = args.get(1).cloned().unwrap_or_default();
            let r = vm.run_script(&text, "");
            let ok = finish(&mut vm, r.as_ref().map(|_| ()).map_err(Clone::clone));
            if let (Ok(v), 0) = (r, ok) {
                if !v.is_undefined() {
                    println!("{}", vm.inspect(&v));
                }
            }
            ok
        }
        Some(file) => {
            vm.set_arguments(&args[1..]);
            let r = vm.run_file(file, module);
            finish(&mut vm, r)
        }
    };
    #[cfg(feature = "stats")]
    cognet_js::stats::show();
    if time {
        eprintln!("{:.1} ms", start.elapsed().as_secs_f64() * 1000.0);
    }
    code
}

/// Do what is left to do, and show errors.
fn finish(vm: &mut Vm, r: Result<(), Halt>) -> i32 {
    let r = r.and_then(|_| vm.run_until_idle());
    if let Err(h) = r {
        eprintln!("{}", describe(vm, &h));
        return 1;
    }
    let left = vm.take_unhandled();
    for v in &left {
        eprintln!("Uncaught (in promise) {}", vm.inspect(v));
    }
    !left.is_empty() as i32
}

fn talk(vm: &mut Vm) -> i32 {
    let input = std::io::stdin();
    let mut lines = input.lock().lines();
    loop {
        print!("> ");
        let _ = std::io::stdout().flush();
        let Some(Ok(line)) = lines.next() else {
            println!();
            return 0;
        };
        match vm.run_script(&line, "") {
            Ok(v) => println!("{}", vm.inspect(&v)),
            Err(h) => println!("{}", describe(vm, &h)),
        }
        finish(vm, Ok(()));
    }
}
