// The functions of the pages in this directory. A page calls `test`, and its function writes lines with `out`.
const lines = [];
const out = (...values) => lines.push(values.join(' '));
const el = (e) => typeof e === 'string' ? document.querySelector(e) : e;
const round = (v) => Math.round(v * 10) / 10;
const box = (r) => [r.x, r.y, r.width, r.height].map(round).join(',');
const rect = (e) => box(el(e).getBoundingClientRect());
const rects = (e) => [...el(e).getClientRects()].map(box).join(' ');
const style = (e, name, pseudo) => getComputedStyle(el(e), pseudo)[name];
// The rectangles of a part of a text node.
const textRects = (node, from, to) => {
    const range = document.createRange();
    range.setStart(node, from);
    range.setEnd(node, to);
    return [...range.getClientRects()].map(box).join(' ');
};
const allRects = () => document.querySelectorAll('[id]').forEach((e) => out(e.id, rect(e)));
const attempt = (name, run) => {
    try {
        out(name, run());
    } catch (e) {
        out(name, e.name);
    }
};
// Runs `run` when the font "blocks" is there.
const test = (run) => document.fonts.load('10px blocks').then(run).catch((e) => out(e.name, e.message)).then(() => {
    const pre = document.createElement('pre');
    pre.id = 'out';
    pre.textContent = lines.join('\n');
    document.body.append(pre);
});
