// The text of a value of a log line.
const show = (v) => {
  switch (typeof v) {
    case 'string': return JSON.stringify(v);
    case 'undefined': return 'undefined';
    case 'function': return 'function';
    case 'object': break;
    default: return Object.is(v, -0) ? '-0' : String(v);
  }
  if (v === null) return 'null';
  if (Array.isArray(v)) return '[' + Array.from(v, (x, i) => (i in v ? show(x) : 'hole')).join(',') + ']';
  if (v instanceof Date) return `Date(${v.getTime()})`;
  if (v instanceof ArrayBuffer) return `ArrayBuffer(${new Uint8Array(v).join()})`;
  if (Object.getPrototypeOf(v) === Object.prototype) return '{' + Object.keys(v).map((k) => `${k}:${show(v[k])}`).join(',') + '}';
  return Object.prototype.toString.call(v);
};
// Runs one case and gives its lines.
const runCase = async (name) => {
  const lines = [];
  const log = (...items) => { lines.push(items.map((x) => (typeof x === 'string' ? x : show(x))).join(' | ')); };
  try {
    await Promise.race([cases[name](log, 'db ' + name), wait(5000).then(() => log('THE CASE DID NOT END'))]);
  } catch (e) {
    log('THE CASE FAILED', e.name, e.message);
  }
  return `## ${name}\n${lines.join('\n')}\n`;
};
