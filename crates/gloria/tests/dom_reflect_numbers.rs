//! The reflected IDL attributes with a number type (HTML Standard, section 2.6.1): `long`, `long` limited to only
//! non-negative numbers, `unsigned long`, `unsigned long` limited to only positive numbers (with and without
//! fallback), `unsigned long` clamped to a range, and the default of `tabIndex` (section 6.6.3). The getters parse
//! with the microsyntaxes of HTML: only ASCII white space comes before a number.

mod common;

use common::{harness, Harness};

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// `get(tag, prop, attr, values)`: the getter for each value of the attribute (`null` removes it).
/// `set(tag, prop, attr, values)`: the attribute after each assignment, or the name of the exception.
const HELPERS: &str = "
  const get = (tag, prop, attr, values) => values.map((v) => {
    const e = document.createElement(tag);
    if (v !== null) e.setAttribute(attr, v);
    return e[prop];
  });
  const set = (tag, prop, attr, values) => values.map((v) => {
    const e = document.createElement(tag);
    try { e[prop] = v; return e.getAttribute(attr); } catch (x) { return x.name; }
  });";

#[test]
fn a_long_uses_the_rules_for_parsing_integers_and_the_range_of_long() {
    let mut h = harness("<body>");
    let out = eval(
        &mut h,
        &format!(
            "{HELPERS}
             return [get('li', 'value', 'value', [null, '\\u00a05', ' \\t5', '5abc', '+7', '-3', '2147483647', '2147483648', '-2147483648', '-2147483649', 'x', '']),
                     get('ol', 'start', 'start', [null, '\\u00a02', '2147483648', '-4']),
                     get('pre', 'width', 'width', [null, '80']),
                     set('li', 'value', 'value', [3.9, -0, 2147483648, -1, 'x', 4294967297])];"
        ),
    );
    assert_eq!(
        out,
        r#"[[0,0,5,5,7,-3,2147483647,0,-2147483648,0,0,0],[1,1,1,-4],[0,80],["3","0","-2147483648","-1","0","1"]]"#
    );
}

#[test]
fn a_long_limited_to_non_negative_numbers_gives_minus_one_and_throws_for_a_negative_value() {
    let mut h = harness("<body>");
    let out = eval(
        &mut h,
        &format!(
            "{HELPERS}
             const values = [null, '5', '-1', '-0', '\\u00a05', '2147483648', 'x'];
             return [get('input', 'maxLength', 'maxlength', values), get('input', 'minLength', 'minlength', values),
                     get('textarea', 'maxLength', 'maxlength', values), get('textarea', 'minLength', 'minlength', values),
                     set('input', 'maxLength', 'maxlength', [7, 0, -1, 2147483648]), set('textarea', 'minLength', 'minlength', [-0.5, -1])];"
        ),
    );
    assert_eq!(
        out,
        r#"[[-1,5,-1,0,-1,-1,-1],[-1,5,-1,0,-1,-1,-1],[-1,5,-1,0,-1,-1,-1],[-1,5,-1,0,-1,-1,-1],["7","0","IndexSizeError","IndexSizeError"],["0","IndexSizeError"]]"#
    );
}

#[test]
fn an_unsigned_long_keeps_the_range_0_to_2147483647() {
    let mut h = harness("<body>");
    let out = eval(
        &mut h,
        &format!(
            "{HELPERS}
             const values = [null, '3', '-1', '\\u00a03', '2147483647', '2147483648'];
             return [get('select', 'size', 'size', values), get('object', 'hspace', 'hspace', values), get('img', 'vspace', 'vspace', values),
                     get('source', 'width', 'width', values),
                     set('select', 'size', 'size', [4, -1, 2147483648, 2147483647]), set('img', 'hspace', 'hspace', [-1, 6])];"
        ),
    );
    assert_eq!(
        out,
        r#"[[0,3,0,0,2147483647,0],[0,3,0,0,2147483647,0],[0,3,0,0,2147483647,0],[0,3,0,0,2147483647,0],["4","0","0","2147483647"],["0","6"]]"#
    );
}

#[test]
fn a_positive_unsigned_long_throws_for_zero_and_the_fallback_kind_sets_the_default() {
    let mut h = harness("<body>");
    let out = eval(
        &mut h,
        &format!(
            "{HELPERS}
             const values = [null, '7', '0', '-5', '', '\\u00a07', '2147483648'];
             return [get('input', 'size', 'size', values), get('textarea', 'cols', 'cols', values), get('textarea', 'rows', 'rows', values),
                     set('input', 'size', 'size', [5, 0, -1, 2147483648]), set('textarea', 'cols', 'cols', [5, 0, -1]),
                     set('textarea', 'rows', 'rows', [0, 3])];"
        ),
    );
    assert_eq!(
        out,
        r#"[[20,7,20,20,20,20,20],[20,7,20,20,20,20,20],[2,7,2,2,2,2,2],["5","IndexSizeError","20","20"],["5","20","20"],["2","3"]]"#
    );
}

#[test]
fn a_clamped_unsigned_long_gives_the_nearest_end_of_its_range() {
    let mut h = harness("<body>");
    let out = eval(
        &mut h,
        &format!(
            "{HELPERS}
             const values = [null, '0', '3', '1001', '70000', '\\u00a02', '-1', '2147483648'];
             const cell = document.createElement('td');
             cell.colSpan = 0;
             return [get('td', 'colSpan', 'colspan', values), get('th', 'rowSpan', 'rowspan', values), get('col', 'span', 'span', values),
                     [cell.getAttribute('colspan'), cell.colSpan], set('td', 'rowSpan', 'rowspan', [0, -1, 70000])];"
        ),
    );
    assert_eq!(
        out,
        r#"[[1,1,3,1000,1000,1,1,1000],[1,0,3,1001,65534,1,1,65534],[1,1,3,1000,1000,1,1,1000],["0",1],["0","1","70000"]]"#
    );
}

#[test]
fn tab_index_has_the_default_of_the_element() {
    let mut h = harness(
        "<body><details><summary id=s1>a</summary><summary id=s2>b</summary></details>
         <svg><a id=sa></a><g id=sg></g></svg>",
    );
    let out = eval(
        &mut h,
        &format!(
            "{HELPERS}
             const tags = ['div', 'span', 'a', 'area', 'button', 'frame', 'iframe', 'input', 'object', 'select', 'textarea', 'summary'];
             return [tags.map((t) => document.createElement(t).tabIndex),
                     get('div', 'tabIndex', 'tabindex', ['3', '\\u00a03', 'x', '-2', '2147483648']),
                     get('button', 'tabIndex', 'tabindex', ['x', '\\u00a01', '-1']),
                     [document.getElementById('s1').tabIndex, document.getElementById('s2').tabIndex],
                     [document.getElementById('sa').tabIndex, document.getElementById('sg').tabIndex],
                     set('div', 'tabIndex', 'tabindex', [2147483648, -1.5, 'x'])];"
        ),
    );
    assert_eq!(
        out,
        r#"[[-1,-1,0,0,0,0,0,0,0,0,0,-1],[3,-1,-1,-2,-1],[0,0,-1],[0,-1],[0,-1],["-2147483648","-1","0"]]"#
    );
}

#[test]
fn the_size_of_an_image_that_is_not_rendered_comes_from_its_attributes() {
    let mut h = harness("<body>");
    let out = eval(
        &mut h,
        "const i = new Image();
         i.setAttribute('width', '50px');
         i.setAttribute('height', '\\u00a020');
         const a = [i.width, i.height];
         i.width = -1;
         i.height = 2147483648;
         return [a, i.getAttribute('width'), i.getAttribute('height')];",
    );
    assert_eq!(out, r#"[[50,0],"0","0"]"#);
}

#[test]
fn the_string_attributes_of_a_table_keep_their_text() {
    let mut h = harness("<body>");
    let out = eval(
        &mut h,
        "const t = document.createElement('table');
         t.cellPadding = null;
         t.cellSpacing = ' 2';
         t.border = 1;
         t.width = '50%';
         const i = document.createElement('img');
         i.border = null;
         return [t.getAttribute('cellpadding'), t.cellSpacing, t.border, t.width, i.getAttribute('border')];",
    );
    assert_eq!(out, r#"[""," 2","1","50%",""]"#);
}

#[test]
fn the_numbers_of_meter_and_progress_use_the_rules_for_floating_point_numbers() {
    let mut h = harness("<body>");
    let out = eval(
        &mut h,
        "const m = document.createElement('meter');
         m.setAttribute('max', ' 1e1');
         m.setAttribute('value', '5x');
         const p = document.createElement('progress');
         p.setAttribute('max', '\\u00a04');
         p.setAttribute('value', '.5');
         return [m.max, m.value, p.max, p.value];",
    );
    assert_eq!(out, "[10,5,1,0.5]");
}
