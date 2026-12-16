// The functions of the `members-*.html` pages.
const show = (v, depth = 0) => {
    if (v === null || v === undefined || typeof v === 'number' || typeof v === 'boolean') return String(v);
    if (typeof v === 'string') return JSON.stringify(v);
    if (typeof v === 'function') return `fn ${v.name}/${v.length}`;
    if (Array.isArray(v)) return '[' + v.map((x) => show(x, depth + 1)).join(', ') + ']';
    if (v instanceof Error || v instanceof DOMException) return v.name;
    if (v instanceof Node) return v.nodeName + (v.id ? '#' + v.id : '');
    const tag = Object.prototype.toString.call(v).slice(8, -1);
    return tag !== 'Object' || depth > 2 ? tag : '{' + Object.keys(v).map((k) => k + ': ' + show(v[k], depth + 1)).join(', ') + '}';
};
// `t(name, run)` writes one line: the result of `run`, the result of its promise, or the name of its error.
const lines = [], waits = [];
const t = (name, run) => {
    const i = lines.push('') - 1;
    const put = (text) => { lines[i] = name + ' = ' + text; };
    try {
        const v = run();
        if (v && typeof v.then === 'function') waits.push(v.then((x) => put(show(x)), (e) => put('rejects ' + e.name)));
        else put(show(v));
    } catch (e) {
        put('throws ' + e.name);
    }
};
// `#out` gets the lines when each promise is done.
const end = () => Promise.all(waits).then(() => {
    const pre = document.createElement('pre');
    pre.id = 'out';
    pre.textContent = lines.join('\n');
    document.body.append(pre);
});
