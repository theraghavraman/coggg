# How Cognet JS works

For those who want to work on it. Sizes and names are of version 0.2.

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
makes the engine possible without `unsafe` but for machine code: a stale
number can lead to the wrong object, never to memory that isn't an object.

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
time is about as much as was alive then, but not before 8 MB. The roots are
the registers of all running functions, globals, jobs that wait, and
`vm.temps`.

Small pieces come from `alloc.rs` if the program that uses the engine says so
(`cjs` does): lists of free pieces, one for each size and thread.

**The rule for functions written in Rust:** an object you hold in a Rust
variable while you allocate or call anything must be reachable, so give it to
`vm.keep(&value)` or `vm.guard(id)`; what `alloc` and `call` return is kept
already. All of it is let go when your function returns. Forgetting it shows
up at once with `test262 --collect-every 150`, which collects after every 150
bytes.

Generators and async functions keep a copy of their registers while they wait.

## Several worlds: realms

A page and the frames in it may use each other's objects, but each has its
own `Array`, its own `Object.prototype` and its own global variables. So one
`Vm` can hold several *realms* (`realm.rs`): `new_realm()` makes one,
`in_realm(r, f)` runs something in it. They share the heap, the shapes and
the names; what differs is in `World`, which is swapped when a function of
another realm is called. A function knows its realm (`Code.realm`,
`Native.realm`), and so does every prototype object that belongs to one, so
that `new other.Array()` makes an array of the other world. `let_go(r)` ends a
realm: it stays alive only as long as one of its functions is still held.

Machine code calls a function directly only if it is of the realm it was made
for.

## Reading once, running many times

Every page needs the browser's own scripts first. `read_script` reads them
once, `run_read` runs what was read in any engine of the same thread that was
begun with the same names (`Vm::with_atoms`).

## Machine code

`jit/` makes it, for functions that were called or went round a loop some
hundred times.

    code ─ flow.rs (what is still wanted where) ─ comp.rs ─ x64.rs or a64.rs ─► mem.rs

**It is the interpreter's equal, not its successor.** A function's registers
stay at their places on the engine's stack, and its `Frame` on the list of
frames. So machine code can stop at any instruction and the interpreter goes
on with it; a loop that runs already can go over to machine code; errors,
generators and the collector don't know the difference. Calling a function
from machine code is a new frame and a jump, never a call of the processor's,
so that the depth of a program is no matter of the real stack.

**It guesses.** `comp.rs` goes through a function noting, for each register,
what kind of value it has and where (`Rs`), again and again until what it
takes for true at the head of each loop holds on every way there. Numbers in
busy loops get a *home* in the processor. What can't be known is guessed: from
what the caches in `Code` have seen, and from the values that the registers
and the properties behind them have at that moment (`foresee`). The code
checks each guess, and if one is wrong it *leaves*: `Vm::left` notes what was
wrong, and after a dozen times the function is made anew without that guess.
What was learned is kept in `Learned::hints`, some bits for each instruction.

**Ways out of it**, from cheap to dear: `light`, for what needs the engine but
can't call anything of the program's (a new object, joining strings): the
homes stay as they are. `heavy`: do the instruction the interpreter's way;
everything goes to the stack and is fetched again after. `leave`: the
interpreter goes on.

**Rules.**

- A guess may be wrong, a fact may not. `Rs` holds facts. If you add one, ask
  what `heavy`, `light`, `meet` and `convert` do to it.
- Nothing may be changed before the last `leave` of an instruction, as the
  interpreter does the whole instruction again.
- `clean` says that what is on the stack isn't counted. Letting go of a value
  without writing another one over it would let go of it twice.
- Objects that machine code knows by number must stay or be noticed when they
  go: `pins`.
- Where things are in memory is looked up at the start (`layout.rs`), and if
  something isn't as expected there is no machine code.

Memory for code can be written or run, never both at once. On macOS a signed
program needs the entitlement `com.apple.security.cs.allow-jit`; without it,
or where a system forbids it, everything is interpreted.

## Limits

`vm.limits` has a time, a size for the heap, a counter of the memory of the
whole program that a host can lend, a depth for calls, and extra time for
WebAssembly. The interpreter and machine code look at them after a few
thousand jumps and calls, and built-in functions with loops call `vm.tick`. A stop is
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

With `--features stats`, `cjs` tells more if these are set:

- `CJS_STATS`: what was interpreted, and what machine code had to ask the
  engine for, by line of the program. That is where to look first.
- `CJS_JIT=1`: each function that was made into machine code, and each guess
  that went wrong; `=2` also shows what was found out about each instruction.
- `CJS_ASM=FOLDER`: the machine code itself, for a disassembler.
- `CJS_CODE`: the instructions of each function.

Octane and the like are run with `cjs FILE`.
