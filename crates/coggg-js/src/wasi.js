// Runs a WebAssembly program from the command line: the part of WASI
// (preview 1) that programs need to print, read what is typed, and look at
// the clock. They get no files.
(bytes, args, env, sys) => {
  let memory;
  const view = () => new DataView(memory.buffer);
  const part = (at, n) => new Uint8Array(memory.buffer, at, n);
  const ascii = (s) => Uint8Array.from(unescape(encodeURIComponent(s)), (c) => c.charCodeAt(0));
  const DONE = 0, BAD = 8, INVALID = 28, MISSING = 52, SEEK = 70;
  const list = (all, pointers, at) => {
    const v = view();
    for (const s of all) {
      const b = ascii(s + '\0');
      v.setUint32(pointers, at, true);
      part(at, b.length).set(b);
      pointers += 4;
      at += b.length;
    }
    return DONE;
  };
  const sizes = (all, count, size) => {
    view().setUint32(count, all.length, true);
    view().setUint32(size, all.reduce((n, s) => n + ascii(s).length + 1, 0), true);
    return DONE;
  };
  const time = (id) => BigInt(Math.round(id === 0 ? Date.now() * 1e6 : performance.now() * 1e6));
  const parts = (at, n) => Array.from({ length: n }, (_, i) =>
    [view().getUint32(at + 8 * i, true), view().getUint32(at + 8 * i + 4, true)]);
  const wasi = {
    args_get: (p, at) => list(args, p, at),
    args_sizes_get: (n, size) => sizes(args, n, size),
    environ_get: (p, at) => list(env, p, at),
    environ_sizes_get: (n, size) => sizes(env, n, size),
    clock_res_get: (id, at) => (view().setBigUint64(at, 1000n, true), DONE),
    clock_time_get: (id, _, at) => (view().setBigUint64(at, time(id), true), DONE),
    fd_write(fd, at, n, out) {
      if (fd !== 1 && fd !== 2) return BAD;
      let sum = 0;
      for (const [from, len] of parts(at, n)) {
        sys.write(fd, part(from, len));
        sum += len;
      }
      view().setUint32(out, sum, true);
      return DONE;
    },
    fd_read(fd, at, n, out) {
      if (fd !== 0) return BAD;
      let sum = 0;
      for (const [to, len] of parts(at, n)) {
        const got = len ? sys.read(len) : new Uint8Array();
        part(to, got.length).set(got);
        sum += got.length;
        if (got.length < len) break;
      }
      view().setUint32(out, sum, true);
      return DONE;
    },
    fd_close: (fd) => (fd < 3 ? DONE : BAD),
    fd_seek: (fd) => (fd < 3 ? SEEK : BAD),
    fd_tell: (fd) => (fd < 3 ? SEEK : BAD),
    fd_sync: () => DONE,
    fd_datasync: () => DONE,
    fd_fdstat_get(fd, at) {
      if (fd > 2) return BAD;
      part(at, 24).fill(0);
      view().setUint8(at, 2); // a terminal
      view().setBigUint64(at + 8, fd ? 64n : 2n, true);
      return DONE;
    },
    fd_fdstat_set_flags: (fd) => (fd < 3 ? DONE : BAD),
    fd_filestat_get(fd, at) {
      if (fd > 2) return BAD;
      part(at, 64).fill(0);
      view().setUint8(at + 16, 2);
      return DONE;
    },
    fd_prestat_get: () => BAD,
    fd_prestat_dir_name: () => BAD,
    poll_oneoff(at, out, n, count) {
      if (!n) return INVALID;
      // Only clocks: wait for the earliest.
      let least = Infinity, which = 0;
      for (let i = 0; i < n; i++) {
        const s = at + 48 * i;
        if (view().getUint8(s + 8) !== 0) continue;
        let t = view().getBigUint64(s + 24, true);
        if (view().getUint16(s + 40, true) & 1) t -= time(view().getUint32(s + 16, true));
        if (Number(t) < least) [least, which] = [Number(t), s];
      }
      if (which) sys.sleep(Math.max(0, least) / 1e6);
      part(out, 32).fill(0);
      if (which) view().setBigUint64(out, view().getBigUint64(which, true), true);
      view().setUint32(count, 1, true);
      return DONE;
    },
    proc_exit(code) {
      sys.exit(code);
    },
    random_get: (at, n) => (sys.random(part(at, n)), DONE),
    sched_yield: () => DONE,
  };
  const module = new WebAssembly.Module(bytes, { builtins: ['js-string'], importedStringConstants: '_' });
  const wanted = WebAssembly.Module.imports(module);
  const imports = {};
  let line = '';
  const put = (c) => {
    line += String.fromCharCode(c);
    if (c === 10) {
      sys.write(1, ascii(line));
      line = '';
    }
  };
  for (const { module: m, name, kind } of wanted) {
    const o = (imports[m] ??= {});
    if (m.startsWith('wasi_') && kind === 'function') o[name] = wasi[name] ?? (() => MISSING);
    // What MoonBit's programs print with.
    else if (m === 'spectest' && name === 'print_char') o[name] = put;
    else throw new Error(`This program needs "${m}" "${name}", which only a page can give it`);
  }
  const { exports } = new WebAssembly.Instance(module, imports);
  memory = exports.memory ?? Object.values(exports).find((e) => e instanceof WebAssembly.Memory);
  if (exports._start) exports._start();
  else if (exports._initialize) exports._initialize();
  const name = args[1];
  if (!exports._start && typeof exports[name] === 'function') {
    const given = args.slice(2).map((a) => (/^-?\d+n$/.test(a) ? BigInt(a.slice(0, -1)) : Number(a)));
    const result = exports[name](...given);
    if (result !== undefined) console.log(result);
  } else if (!exports._start) {
    const f = Object.keys(exports).filter((k) => typeof exports[k] === 'function');
    console.log(`No _start. Functions to call by name: ${f.join(', ') || 'none'}`);
  }
  if (line) sys.write(1, ascii(line));
}
