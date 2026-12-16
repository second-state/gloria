// Writes what the browser does with each value of `values.js`. One line has one name and the results of its values:
//   -     the browser rejects the value
//   =     the text of the declaration is the value, and the computed value is the same text
//   A     the text of the declaration is A, and the computed value is the same text
//   A > B the computed value is B (`=` for A: the text is the value)
//   !     (before a result) `CSS.supports` and the parser do not agree
// `^NAME` means: the results of NAME, with this name in the place of NAME.
const lines = [];
// The values of each line, for the test.
window.samples = [];
const split = (list) => {
    // The separator is `; ` outside of brackets and quotes.
    const parts = [];
    let depth = 0, quote = '', from = 0;
    for (let i = 0; i < list.length; i++) {
        const c = list[i];
        if (quote) { if (c === '\\') i++; else if (c === quote) quote = ''; }
        else if (c === '"' || c === "'") quote = c;
        else if (c === '{') depth++;
        else if (c === '}') depth--;
        else if (c === ';' && depth <= 0 && (list[i + 1] === ' ' || i + 1 === list.length)) { parts.push(list.slice(from, i).trim()); from = i + 1; depth = 0; }
    }
    parts.push(list.slice(from).trim());
    return parts;
};
const values = (list) => split(list).flatMap((v) => v[0] === '@' && LISTS[v.slice(1)] ? split(LISTS[v.slice(1)]) : [v]);
const file = (text) => text.replace(/url\("file:[^"]*\/([^"\/]*)"\)/g, 'url("$1")');
// The text of a value comes from an element without a box, so that it is not a used value. Without a box, Chrome has no
// matrix for a transform.
const hidden = document.createElement('div');
hidden.style.display = 'none';
hidden.innerHTML = '<p><i></i></p>';
const shown = document.createElement('div');
shown.innerHTML = '<style>.shown { width: 100px; height: 50px }</style><p class=shown></p>';
document.documentElement.style.font = '16px/1.2 blocks';
document.body.append(hidden, shown);
const declaration = (name, value) => {
    const target = /^(-webkit-)?transform$/.test(name) ? shown.lastChild : hidden.firstChild.firstChild;
    target.style.cssText = '';
    target.style.setProperty(name, value);
    const text = target.style.getPropertyValue(name), longhands = target.style.length;
    const computed = longhands ? file(getComputedStyle(target).getPropertyValue(name)) : '';
    const accepted = longhands > 0;
    const wrong = CSS.supports(name, value) === accepted ? '' : '!';
    target.style.cssText = '';
    if (!accepted) return wrong + '-';
    return wrong + (text === value ? '=' : text) + (computed === text ? '' : ' > ' + computed);
};
const group = (names, list, run) => {
    let first;
    for (const name of names) {
        const text = values(list).map((v) => run(name, v)).join(' ¦ ');
        samples.push(values(list).join(' ¦ '));
        lines.push(name + ': ' + (first && first.text === text ? '^' + first.name : text));
        first ??= { name, text };
    }
};
const merged = new Map();
for (const line of VALUES.trim().split('\n')) {
    const at = line.indexOf('|');
    const names = line.slice(0, at).split(' '), list = line.slice(at + 1);
    for (const name of names) merged.set(name, merged.has(name) ? merged.get(name) + '; ' + list : list);
}
const groups = new Map();
for (const [name, list] of merged) groups.set(list, [...(groups.get(list) ?? []), name]);
const run = (what) => {
    if (what === 'properties') for (const [list, names] of groups) group(names, list, declaration);
    if (what === 'values') {
        group(['color'], COLORS, declaration);
        group(['background-image'], GRADIENTS, declaration);
        group(['width', 'margin-left', 'font-size', 'line-height', 'transform'], LENGTHS, (n, v) => declaration(n, n === 'transform' ? `translateX(${v})` : v));
        const names = ['width', 'color', 'display', 'grid-template-columns', 'font-family', 'transform', 'margin', 'background', 'all'];
        group(names, LISTS.wide, declaration);
    }
    if (what === 'rules') {
        const sheet = document.createElement('style');
        document.head.append(sheet);
        for (const s of split(SELECTORS)) {
            sheet.textContent = s + ' { top: 0 }';
            const rules = [...sheet.sheet.cssRules], known = CSS.supports(`selector(${s})`);
            const text = rules.length === 1 ? rules[0].selectorText : rules.length ? rules.map((r) => r.cssText).join(' ') : '-';
            lines.push(s + ' : ' + (known === (text !== '-') ? '' : '!') + (text === s ? '=' : text));
        }
        for (const r of split(RULES)) {
            sheet.textContent = r;
            const text = file([...sheet.sheet.cssRules].map((r) => r.cssText).join(' ').replace(/\s+/g, ' ')) || '-';
            lines.push(r + ' : ' + (text === r ? '=' : text));
        }
        sheet.remove();
        for (const m of split(MEDIA)) {
            const list = matchMedia(m);
            lines.push(m + ' : ' + (list.media === m ? '=' : list.media) + ' ' + list.matches);
        }
    }
    if (what === 'names') {
        // `*`: the name is not in the list of `getComputedStyle`. `= a b`: the longhands.
        const target = hidden.firstChild.firstChild;
        const dash = (n) => n.replace(/[A-Z]/g, (c) => '-' + c.toLowerCase()).replace(/^webkit-/, '-webkit-');
        const computed = new Set(getComputedStyle(document.documentElement));
        const known = new Set();
        for (const key in document.body.style) if (CSS.supports(dash(key), 'initial')) known.add(dash(key));
        for (const name of [...known].sort()) {
            target.style.cssText = '';
            target.style.setProperty(name, 'initial');
            const parts = [...target.style].join(' ');
            target.style.cssText = '';
            lines.push(name + (computed.has(name) ? '' : ' *') + (parts === name ? ': ' + getComputedStyle(target).getPropertyValue(name) : ' = ' + parts));
        }
    }
};
document.fonts.load('10px blocks').then(() => {
    run(document.querySelector('script[data-what]').dataset.what);
    const pre = document.createElement('pre');
    pre.id = 'out';
    pre.textContent = lines.join('\n');
    document.body.append(pre);
});
