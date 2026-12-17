// The functions of the pages for the quirks. Such a page changes its own body for each case, so one document has all cases.
const describe = (e) => {
    const { display } = getComputedStyle(e);
    return e.localName + ':' + (display === 'none' ? display : rect(e));
};
// Writes the rectangles of `html`, `body`, and the elements in the body for each case. A case is the HTML of the
// body, or a list with that HTML, the style of the body, and the style of `html`.
const cases = (list) => {
    for (const [name, value] of Object.entries(list)) {
        const [content, body = '', root = ''] = [].concat(value);
        document.body.style.cssText = body;
        document.documentElement.style.cssText = root;
        document.body.innerHTML = content;
        out(name, describe(document.documentElement), describe(document.body), ...[...document.body.querySelectorAll('*')].filter((e) => !e.matches('br, option, style')).map(describe));
    }
    document.body.innerHTML = document.body.style.cssText = document.documentElement.style.cssText = '';
};
