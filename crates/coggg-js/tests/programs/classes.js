class Base { #n = 1; static #made = 0; static { this.kind = 'base'; } constructor(x) { this.x = x; Base.#made++; } get n() { return this.#n; } set n(v) { this.#n = v; } #secret() { return 'secret ' + this.#n; } tell() { return this.#secret(); } static made() { return Base.#made; } static has(o) { return #n in o; } accessorTest = () => this.x; }
class Child extends Base { y = this.x * 2; constructor(...a) { super(...a); } tell() { return 'child ' + super.tell(); } static create() { return new this(7); } get [Symbol.toStringTag]() { return 'Kid'; } }
const c = Child.create(); c.n += 4;
console.log(c.tell(), c.y, Base.made(), Base.has(c), Base.has({}), String(c), Child.kind, c.accessorTest());
class List extends Array { sum() { return this.reduce((a, b) => a + b, 0); } }
const l = List.from([1, 2, 3]); console.log(l.map((x) => x * 2).sum(), l instanceof List, l.length, l.filter((x) => x > 1) instanceof List);
class Fail extends Error { constructor(m, o) { super(m, o); this.name = 'Fail'; } }
try { throw new Fail('no', { cause: 5 }); } catch (e) { console.log(e instanceof Fail, e instanceof Error, String(e), e.cause); }
try { class A { constructor() { this.x; } } class B extends A { constructor() { this.y = 1; super(); } } new B(); } catch (e) { console.log(e.name); }
const m = (S) => class extends S { mixed() { return 'mixed ' + this.x; } }; console.log(new (m(Base))(9).mixed());
function Old(a) { if (!new.target) return new Old(a); this.a = a; } Old.prototype.get = function () { return this.a; }; console.log(Old(3).get());
console.log(Object.getOwnPropertyNames(Child.prototype).join(), Reflect.construct(Base, [1], Child) instanceof Child);
