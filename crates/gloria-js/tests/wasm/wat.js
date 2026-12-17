// A small reader of the text format of WebAssembly, for the tests of Gloria. `wat(text)` gives the bytes of a module.
// It reads folded expressions only: `(i32.add (local.get $x) (i32.const 1))`. A declaration with `(import "m" "n")`
// comes before the others of its kind. `(type ...)` is not there: each function gives its parameters and its results.
var wat = (() => {
  const VALUE = { i32: 0x7f, i64: 0x7e, f32: 0x7d, f64: 0x7c, v128: 0x7b, funcref: 0x70, externref: 0x6f, exnref: 0x69 };
  const OPS = { unreachable: 0, nop: 1, throw: 8, throw_ref: 10, br: 12, br_if: 13, return: 15, call: 16, return_call: 18, drop: 26, select: 27,
    'local.get': 32, 'local.set': 33, 'local.tee': 34, 'global.get': 35, 'global.set': 36, 'table.get': 37, 'table.set': 38,
    'i32.const': 65, 'i64.const': 66, 'f32.const': 67, 'f64.const': 68, 'ref.null': 0xd0, 'ref.is_null': 0xd1, 'ref.func': 0xd2,
    'table.grow': [0xfc, 15], 'table.size': [0xfc, 16] };
  const list = (first, text) => text.split(' ').forEach((name, i) => { if (name !== '-') OPS[name] = first + i; });
  list(40, 'i32.load i64.load f32.load f64.load i32.load8_s i32.load8_u i32.load16_s i32.load16_u i64.load8_s i64.load8_u i64.load16_s i64.load16_u i64.load32_s i64.load32_u i32.store i64.store f32.store f64.store i32.store8 i32.store16 i64.store8 i64.store16 i64.store32 memory.size memory.grow');
  list(69, 'i32.eqz i32.eq i32.ne i32.lt_s i32.lt_u i32.gt_s i32.gt_u i32.le_s i32.le_u i32.ge_s i32.ge_u i64.eqz i64.eq i64.ne i64.lt_s i64.lt_u');
  list(103, 'i32.clz i32.ctz i32.popcnt i32.add i32.sub i32.mul i32.div_s i32.div_u i32.rem_s i32.rem_u i32.and i32.or i32.xor i32.shl i32.shr_s i32.shr_u i32.rotl i32.rotr i64.clz i64.ctz i64.popcnt i64.add i64.sub i64.mul');
  list(160, 'f64.add f64.sub f64.mul f64.div');
  const ALIGN = { 'i32.load': 2, 'i64.load': 3, 'f32.load': 2, 'f64.load': 3, 'i32.store': 2, 'i64.store': 3, 'f32.store': 2, 'f64.store': 3 };

  const u = (n, out = []) => { do { const b = n & 127; n = Math.floor(n / 128); out.push(n ? b | 128 : b); } while (n); return out; };
  const s = (n, out = []) => { n = BigInt(n); for (;;) { const b = Number(n & 127n); n >>= 7n; if ((n === 0n && !(b & 64)) || (n === -1n && b & 64)) { out.push(b); return out; } out.push(b | 128); } };
  const vec = items => [...u(items.length), ...items.flat()];
  const text = t => { const bytes = []; for (const c of t) bytes.push(c.charCodeAt(0)); return bytes; };
  const name = t => vec(text(t));
  const float = (Type, x) => [...new Uint8Array(new Type([x]).buffer)];

  function parse(source) {
    const tokens = source.replace(/;;[^\n]*/g, '').match(/"(?:[^"\\]|\\.)*"|[()]|[^\s()"]+/g);
    let at = 0;
    const item = () => {
      const t = tokens[at++];
      if (t === '(') { const l = []; while (tokens[at] !== ')') l.push(item()); at++; return l; }
      if (t[0] === '"') return { text: t.slice(1, -1).replace(/\\([0-9a-f]{2})/g, (_, h) => String.fromCharCode(parseInt(h, 16))) };
      return t;
    };
    return item();
  }

  return source => {
    const module = parse(source);
    const types = [], names = { func: {}, memory: {}, table: {}, global: {}, tag: {} }, counts = { func: 0, memory: 0, table: 0, global: 0, tag: 0 };
    const imports = [], exports = [], own = { func: [], memory: [], table: [], global: [], tag: [] }, elements = [], data = [], codes = [];
    let start = null;
    const type = (params, results) => {
      const t = [0x60, ...vec(params.map(p => VALUE[p])), ...vec(results.map(r => VALUE[r]))], key = t.join();
      let i = types.findIndex(x => x.join() === key);
      if (i < 0) i = types.push(t) - 1;
      return i;
    };
    const ref = (kind, x) => x in names[kind] ? names[kind][x] : Number(x);
    const limits = l => l.length > 1 ? [1, ...u(Number(l[0])), ...u(Number(l[1]))] : [0, ...u(Number(l[0]))];

    const fields = [];
    for (const [kind, ...rest] of module.slice(1)) {
      if (!(kind in own)) { fields.push([kind, rest]); continue; }
      const index = counts[kind]++;
      if (typeof rest[0] === 'string' && rest[0][0] === '$') names[kind][rest.shift()] = index;
      let from = null;
      while (Array.isArray(rest[0]) && (rest[0][0] === 'export' || rest[0][0] === 'import')) {
        const [what, a, b] = rest.shift();
        if (what === 'export') exports.push([...name(a.text), { func: 0, table: 1, memory: 2, global: 3, tag: 4 }[kind], ...u(index)]);
        else from = [...name(a.text), ...name(b.text)];
      }
      fields.push([kind, rest, from]);
    }
    for (const [kind, rest, from] of fields) {
      if (kind === 'func' || kind === 'tag') {
        const locals = {}, params = [], results = [], extra = [];
        while (Array.isArray(rest[0]) && ['param', 'result', 'local'].includes(rest[0][0])) {
          const [what, ...l] = rest.shift();
          if (l[0]?.[0] === '$') locals[l.shift()] = params.length + extra.length;
          ({ param: params, result: results, local: extra })[what].push(...l);
        }
        const t = type(params, results);
        if (kind === 'tag') { from ? imports.push([...from, 4, 0, ...u(t)]) : own.tag.push([0, ...u(t)]); continue; }
        if (from) { imports.push([...from, 0, ...u(t)]); continue; }
        own.func.push(u(t));
        codes.push({ rest, locals, extra });
      } else if (kind === 'memory') from ? imports.push([...from, 2, ...limits(rest)]) : own.memory.push(limits(rest));
      else if (kind === 'table') { const t = [VALUE[rest.pop()], ...limits(rest)]; from ? imports.push([...from, 1, ...t]) : own.table.push(t); }
      else if (kind === 'global') {
        const t = Array.isArray(rest[0]) ? [VALUE[rest[0][1]], 1] : [VALUE[rest[0]], 0];
        from ? imports.push([...from, 3, ...t]) : own.global.push([...t, ...expression(rest[1], {}, []), 11]);
      } else if (kind === 'start') start = ref('func', rest[0]);
      else if (kind === 'elem') elements.push([0, ...expression(rest[0], {}, []), 11, ...vec(rest.slice(1).map(f => u(ref('func', f))))]);
      else if (kind === 'data') data.push([0, ...expression(rest[0], {}, []), 11, ...vec([...text(rest[1].text)])]);
      else throw new Error('unknown field ' + kind);
    }

    function body(list, locals, labels) { return list.flatMap(e => expression(e, locals, labels)); }
    function block(rest) {
      const label = rest[0]?.[0] === '$' && typeof rest[0] === 'string' ? rest.shift() : null;
      const params = [], results = [];
      while (Array.isArray(rest[0]) && (rest[0][0] === 'result' || rest[0][0] === 'param')) { const [w, ...l] = rest.shift(); (w === 'param' ? params : results).push(...l); }
      return [label, params.length || results.length > 1 ? s(type(params, results)) : results.length ? [VALUE[results[0]]] : [0x40]];
    }
    function expression([op, ...rest], locals, labels) {
      const label = x => x[0] === '$' ? labels.indexOf(x) : Number(x);
      if (op === 'block' || op === 'loop') {
        const [l, t] = block(rest);
        return [op === 'block' ? 2 : 3, ...t, ...body(rest, locals, [l, ...labels]), 11];
      }
      if (op === 'if') {
        const [l, t] = block(rest), then = rest.findIndex(x => x[0] === 'then');
        const inner = [l, ...labels], other = rest[then + 1];
        return [...body(rest.slice(0, then), locals, labels), 4, ...t, ...body(rest[then].slice(1), locals, inner), ...(other ? [5, ...body(other.slice(1), locals, inner)] : []), 11];
      }
      if (op === 'try_table') {
        const [l, t] = block(rest), catches = [];
        while (String(rest[0]?.[0]).startsWith('catch')) {
          const [kind, ...c] = rest.shift(), tagged = !kind.startsWith('catch_all');
          catches.push([{ catch: 0, catch_ref: 1, catch_all: 2, catch_all_ref: 3 }[kind], ...(tagged ? u(ref('tag', c.shift())) : []), ...u(label(c[0]))]);
        }
        return [0x1f, ...t, ...vec(catches), ...body(rest, locals, [l, ...labels]), 11];
      }
      if (op === 'br_table') {
        const targets = []; while (typeof rest[0] === 'string') targets.push(label(rest.shift()));
        return [...body(rest, locals, labels), 14, ...vec(targets.slice(0, -1).map(x => u(x))), ...u(targets.at(-1))];
      }
      if (op === 'call_indirect' || op === 'return_call_indirect') {
        const params = [], results = [];
        while (rest[0]?.[0] === 'param' || rest[0]?.[0] === 'result') { const [w, ...l] = rest.shift(); (w === 'param' ? params : results).push(...l); }
        return [...body(rest, locals, labels), op === 'call_indirect' ? 17 : 19, ...u(type(params, results)), 0];
      }
      const code = OPS[op];
      if (code === undefined) throw new Error('unknown instruction ' + op);
      let now = [];
      if (op === 'i32.const' || op === 'i64.const') now = s(op === 'i32.const' ? Number(rest.shift()) | 0 : BigInt.asIntN(64, BigInt(rest.shift())));
      else if (op === 'f32.const') now = float(Float32Array, rest.shift());
      else if (op === 'f64.const') now = float(Float64Array, rest.shift());
      else if (op.startsWith('local.')) { const x = rest.shift(); now = u(x in locals ? locals[x] : Number(x)); }
      else if (op.startsWith('global.')) now = u(ref('global', rest.shift()));
      else if (op.startsWith('table.')) now = u(typeof rest[0] === 'string' ? ref('table', rest.shift()) : 0);
      else if (op === 'call' || op === 'return_call' || op === 'ref.func') now = u(ref('func', rest.shift()));
      else if (op === 'throw') now = u(ref('tag', rest.shift()));
      else if (op === 'ref.null') now = [VALUE[rest.shift() + 'ref']];
      else if (op === 'br' || op === 'br_if') now = u(label(rest.shift()));
      else if (op === 'memory.size' || op === 'memory.grow') now = [0];
      else if (/\.(load|store)/.test(op)) {
        let offset = 0;
        if (typeof rest[0] === 'string') offset = Number(rest.shift().slice(7));
        now = [...u(ALIGN[op] ?? (op.includes('32') && op.startsWith('i64') ? 2 : op.includes('16') ? 1 : 0)), ...u(offset)];
      }
      return [...body(rest, locals, labels), ...[code].flat(), ...now];
    }

    const bodies = codes.map(({ rest, locals, extra }) => {
      const b = [...vec(extra.map(t => [1, VALUE[t]])), ...body(rest, locals, []), 11];
      return [...u(b.length), ...b];
    });
    const section = (id, items) => items.length ? (b => [id, ...u(b.length), ...b])(vec(items)) : [];
    const sections = [section(1, types), section(2, imports), section(3, own.func), section(4, own.table), section(5, own.memory), section(13, own.tag),
      section(6, own.global), section(7, exports), start === null ? [] : [8, ...u(u(start).length), ...u(start)], section(9, elements), section(10, bodies), section(11, data)];
    return new Uint8Array([0, 0x61, 0x73, 0x6d, 1, 0, 0, 0, ...sections.flat()]);
  };
})();
