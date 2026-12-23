# How Cognet JS works

For those who want to work on it. Sizes and names are of version 0.1.

## The way of a program

    text ─ lexer ─ parser ─► tree ─ resolve ─ compiler ─► code ─ run ─► values

1. **Lexer** (`lexer.rs`) and **parser** (`parser.rs`, `parse_expr.rs`,
   `parse_ts.rs`) make a tree (`ast.rs`). Early errors are found here. For
   TypeScript the same parser reads types and forgets them; enums, namespaces
   and parameter properties become ordinary tree.
2. **Resolve** (`resolve.rs`) decides for each variable whether a register
   will do, or whether a function inside uses it, so that it must be in
   memory. A direct `eval` or `with` puts all variables it can see in memory.
3. The **compiler** (`compiler.rs` for statements, `comp_expr.rs` for
   expressions, patterns and classes) makes code for a register machine.
   Functions are compiled when they are first called; until then only their
   tree is kept.
4. **Run** (`run.rs`) is one loop over the instructions (`code.rs`).

## Code

An instruction is 8 bytes. It names up to four registers, one byte each, or
fewer and a number. There are some 190; many exist because two steps often
come together (`a < b` and a jump, `x + 1`, `this.name(…)`).

Registers are 250 at most. Two things keep functions of any size within that:
variables that find no register go to memory, and a deeply nested expression
puts what it has so far aside in a list (`Stash`, `Unstash`) and goes on with
the same registers. `Comp::ground` says from where on that is safe: above the
variables and above whatever an exception handler would need.

## Values and objects

`Value` is an enum of 16 bytes: undefined, null, booleans, numbers, strings
and big integers (both shared by counting), symbols, and objects, which are a
number: their place in one large array, the heap (`heap.rs`). That is what
makes the engine possible without `unsafe`: a stale number can lead to the
wrong object, never to memory that isn't an object.

- **Shapes.** Objects with the same properties made in the same order share a
  shape: the list of names and where each is. An instruction that reads a
  property remembers the last shape it saw and the place, and then needs one
  comparison (`Ic` in `code.rs`).
- **Arrays** keep their elements in a `Vec<Value>`; holes are a value of their
  own that no program can see.
- **Strings** are 8 or 16 bits a character, whichever is enough. Joining two
  long ones only notes the two halves; they are put together when a character
  is wanted.

## Memory

A mark-and-sweep collector. It starts when what was allocated since the last
time is about as much as was alive then. The roots are the registers of all
running functions, globals, jobs that wait, and `vm.temps`.

**The rule for functions written in Rust:** an object you hold in a Rust
variable while you allocate or call anything must be reachable, so give it to
`vm.keep(&value)` or `vm.guard(id)`; what `alloc` and `call` return is kept
already. All of it is let go when your function returns. Forgetting it shows
up at once with `test262 --collect-every 150`, which collects after every 150
bytes.

Generators and async functions keep a copy of their registers while they wait.

## Limits

`vm.limits` has a time, a size for the heap, a counter of the memory of the
whole program that a host can lend, a depth for calls, and extra time for
WebAssembly. The interpreter looks at them after a few thousand jumps and
calls, and built-in functions with loops call `vm.tick`. A stop is
`Halt::Stop`. It isn't an exception: no `catch` and no `finally` runs.

Rust code that calls itself (the parser, `JSON.stringify`, regular
expressions, comparing types) asks `stack::low()` how much room is left on the
real stack and fails with an error that programs can catch.

## Regular expressions

`regexp.rs` compiles an expression to its own small code and searches with
backtracking and a stack in the heap. It counts its steps, so that an endless
search is stopped like an endless loop. A look at the first characters a match
can begin with skips most places.

## Modules

`modules.rs` follows the language's own algorithm, with cycles and top-level
`await`. Where files come from is the host's business (`Host::load_module`),
and a host may say `Later` and bring the text when it has it.

## WebAssembly

`wasm/module.rs` reads a module and `wasm/compile.rs` checks each function and
translates it in the same pass to instructions for registers: a value on
WebAssembly's stack has a register it belongs to, but constants and variables
stay where they are until something needs them there, which saves most of the
moving about. `wasm/run.rs` runs the result.

- A memory is the `Vec` of its `ArrayBuffer`. While a function runs, it is lent
  to the loop, so that a load is one bounds check and one read.
- Registers are 64 bits; a reference is an object's number with a mark on it.
  The collector looks at all registers and takes anything that looks like a
  reference for one.
- Types that are the same in shape are one type (`types.rs`), as the garbage
  collection proposal says, so that a cast is a comparison of two numbers and
  a short list.

`wasi.js` has as much of WASI preview 1 as programs need that print, read
their input, look at the clock and end; there are no files.

## Finding out what is slow

`cargo run --release --features stats` counts instructions and pairs of
them. Octane and the like are run with `cjs FILE`.
