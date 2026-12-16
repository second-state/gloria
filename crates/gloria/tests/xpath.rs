//! XPath 1.0 (docs/browser-design.md, section 12, "XPath").

mod common;

use common::{harness, Harness};

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// Compares the lines of a page with the lines that the same page writes in Chrome. `ours` has the cases with another
/// result: the standard says something else, or Chrome gives the nodes in another order.
fn compare(page: &str, chrome: &str, ours: &[(&str, &str)]) {
    let mut h = harness(page);
    let got = js(&mut h, "document.getElementById('out').textContent");
    let mut used = 0;
    let mut wrong = Vec::new();
    let (got, want): (Vec<&str>, Vec<&str>) = (got.lines().collect(), chrome.lines().collect());
    for (got, want) in got.iter().zip(&want) {
        let name = want.split(" => ").next().unwrap_or("");
        let want = match ours.iter().find(|o| o.0 == name) {
            Some((name, value)) => {
                used += 1;
                format!("{name} => {value}")
            }
            None => want.to_string(),
        };
        if *got != want {
            wrong.push(format!("got  {got}\nwant {want}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert_eq!((got.len(), used), (want.len(), ours.len()));
}

#[test]
fn the_expressions_have_the_values_of_chrome() {
    compare(include_str!("xpath/expressions.html"), include_str!("xpath/expressions.txt"), &[
        // Gloria gives each node set in document order. Chrome does not sort an unordered result.
        ("//p/..", "4:BODY #d2"),
        ("//p/ancestor::div", "4:#d1 #d2"),
        ("//p/ancestor::*", "4:HTML BODY #d1 #d2"),
        ("//p/ancestor::*[1]", "4:BODY #d2"),
        ("//p/ancestor-or-self::*[2]", "4:BODY #d2"),
        ("id(\"s1 p2 b1\")", "4:#s1 #b1 #p2"),
        ("//b/preceding::node()", "4:html HEAD META #comment #s1 #text #text"),
        ("//b/preceding::*", "4:HEAD META #s1"),
        ("//p|//li", "4:#p1 #p2 LI LI LI #ws"),
        ("//li|//p|//li", "4:#p1 #p2 LI LI LI #ws"),
        ("(//p)/..", "4:BODY #d2"),
        ("//p[position()]", "4:#p1 #p2 #ws"),
        // The text of a number has each digit and no exponent (XPath 1.0, section 4.2). Chrome gives six digits.
        ("string(1 div 3)", "s:\"0.3333333333333333\""),
        ("string(0.1+0.2)", "s:\"0.30000000000000004\""),
        ("string(1000000*1000000*1000000*1000000)", "s:\"1000000000000000000000000\""),
        ("string(0.0000001)", "s:\"0.0000001\""),
        ("string(123456789012345678)", "s:\"123456789012345680\""),
        ("string(12345.678901234567)", "s:\"12345.678901234567\""),
        // Each position is larger than minus infinity (section 4.2).
        ("substring(\"12345\",-1 div 0)", "s:\"12345\""),
        // A character is a character of Unicode (section 3.6), not a UTF-16 unit.
        ("substring(\"😀abc\",2)", "s:\"abc\""),
        ("string-length(\"😀\")", "n:1"),
    ]);
}

#[test]
fn the_interfaces_do_what_chrome_does() {
    compare(include_str!("xpath/api.html"), include_str!("xpath/api.txt"), &[
        // The `style` attribute changed. Chrome writes the attribute later.
        ("mutate style", "false true !InvalidStateError"),
        // An attribute without an element is in no tree.
        ("free attr", "!NotSupportedError(DOM)"),
        ("free attr .", "!NotSupportedError(DOM)"),
        ("free attr /", "!NotSupportedError(DOM)"),
        // Gloria finds an operand with a wrong type in the parser, Chrome in the evaluation.
        ("expr type err", "!SyntaxError(DOM)"),
        ("expr type err2", "!SyntaxError(DOM)"),
        ("expr type err3", "!SyntaxError(DOM)"),
        // One call for each prefix.
        ("resolver fn", "h,k 4"),
        // Web IDL: the exception of a callback goes to the caller.
        ("resolver throws", "!RangeError"),
        ("resolver bad", "!TypeError"),
        ("result bad", "!TypeError"),
    ]);
}

const TREE: &str = r##"<!doctype html><body><script>
const nodes = (x, c = document) => { const r = document.evaluate(x, c, null, 7); return Array.from({ length: r.snapshotLength }, (_, i) => r.snapshotItem(i)); };
const num = (x, c = document) => document.evaluate(x, c, null, 1).numberValue;
const error = (f) => { try { f(); return 'none'; } catch (e) { return e.name; } };
const wide = (n) => { const b = document.createElement('div'); b.innerHTML = '<div><a href=x><span>1</span></a><a>2</a></div>'.repeat(n); document.body.append(b); return b; };
const deep = (n) => { let e = document.createElement('div'); document.body.append(e); for (let i = 1; i < n; i++) { const c = document.createElement('div'); e.append(c); e = c; } return e; };
</script>"##;

#[test]
fn an_expression_has_a_length_and_a_depth() {
    let mut h = harness(TREE);
    for (code, want) in [
        // A long list of operators has no depth.
        ("num('1' + '+1'.repeat(30000))", "30001"),
        ("num('1' + ' or 1'.repeat(10000))", "1"),
        ("num('-'.repeat(60001) + '1')", "-1"),
        ("num('count(' + '/..|'.repeat(10000) + '/)')", "1"),
        ("num('count(' + './/'.repeat(20000) + '.)') > 0", "true"),
        ("num('1' + '+1'.repeat(40000))", "!RangeError"),
        ("num('('.repeat(100) + '1' + ')'.repeat(100))", "1"),
        ("num('('.repeat(30000) + '1' + ')'.repeat(30000))", "!RangeError"),
        ("num('count(' + 'a['.repeat(20000) + '1' + ']'.repeat(20000) + ')')", "!RangeError"),
        ("num('string('.repeat(8000) + '1' + ')'.repeat(8000))", "!RangeError"),
        // An error stays a SyntaxError.
        ("num('('.repeat(50))", "!SyntaxError"),
    ] {
        let code = format!("{{ let v; try {{ v = {code}; }} catch (e) {{ v = '!' + e.name; }} String(v); }}");
        assert_eq!(js(&mut h, &code), want, "{code}");
    }
}

#[test]
fn the_work_of_usual_expressions_grows_with_the_tree_only() {
    let mut h = harness(TREE);
    h.page.set_step_budget(4_000_000);
    js(&mut h, "wide(10000); ''");
    js(&mut h, "globalThis.last = deep(2000); ''");
    for (code, want) in [
        ("nodes('//a[@href]').length", "10000"),
        ("nodes('//div//span').length", "10000"),
        ("nodes('//a/..').length", "10000"),
        ("nodes('//div/a/following-sibling::a').length", "10000"),
        ("nodes('//a/preceding-sibling::a').length", "10000"),
        ("nodes('//a/ancestor::div').length", "10001"),
        ("nodes('//a[1]').length", "10000"),
        ("nodes('//a[last()]').length", "10000"),
        ("nodes('//a/following::span').length", "9999"),
        ("nodes('//a/preceding::span').length", "10000"),
        ("nodes('//span/preceding::a[1]').length", "9999"),
        ("nodes('//a | //span | //div').length", "42001"),
        ("nodes('//a[span = 1]').length", "10000"),
        ("num('count(//a[. = //span])')", "10000"),
        ("nodes('(//a)[5]').length", "1"),
        ("nodes('//div/div/div').length", "1998"),
        ("nodes('ancestor::*[3]', last).length", "1"),
    ] {
        let got = h.page.eval(code);
        // `. = //span` evaluates the second set for each node: the cost is the product, and the steps stop it.
        if code.contains(". = //span") {
            assert!(got.is_err(), "{code}");
        } else {
            assert_eq!(got.unwrap_or_else(|e| panic!("{code}: {e}")), want, "{code}");
        }
    }
}

#[test]
fn the_budget_of_the_task_stops_an_expression() {
    let mut h = harness(TREE);
    js(&mut h, "wide(2000); ''");
    h.page.set_step_budget(2_000_000);
    for x in [
        "//*[count(//*[count(//*) > 1]) > 1]",
        "//*/following::*[position() < 1000000]",
        "//*[contains(string(/), \"zz\")]",
        "//*[concat(string(/), string(/), string(/)) = \"zz\"]",
    ] {
        let code = format!("try {{ nodes('{x}'); 'end' }} catch (e) {{ 'caught' }}");
        assert!(h.page.eval(&code).is_err(), "{x}");
    }
    assert_eq!(js(&mut h, "nodes('//a').length"), "4000");
}

#[test]
fn a_list_of_nodes_and_a_text_stay_below_the_heap_limit() {
    let mut h = harness(TREE);
    js(&mut h, "wide(3000); document.body.append('x'.repeat(1 << 20)); ''");
    h.page.set_heap_limit(48 << 20);
    h.page.set_step_budget(4_000_000_000);
    // The text of the document has 1 MiB, so this text has 100 MiB.
    let text = format!("concat({}1)", "string(/),".repeat(100));
    assert_eq!(js(&mut h, &format!("error(() => document.evaluate('{text}', document))")), "RangeError");
    // Each context node gives up to 15000 nodes. The list of the step holds each node one time.
    assert_eq!(js(&mut h, "num('count(//a/following::*[position() < 5000])')"), "11997");
    assert_eq!(js(&mut h, "nodes('//a').length"), "6000");
}

#[test]
fn a_result_keeps_its_nodes() {
    let mut h = harness(TREE);
    let code = "{
      document.body.innerHTML = '<p id=x title=t>1</p><p>2</p>';
      const snap = document.evaluate('//p | //@title', document, null, 7);
      const it = document.evaluate('//p', document);
      const attr = document.body.firstChild.getAttributeNode('title');
      document.body.textContent = '';
      const l = [];
      for (let i = 0; i < snap.snapshotLength; i++) l.push(snap.snapshotItem(i).textContent);
      [l.join(), snap.snapshotItem(1) === attr, it.invalidIteratorState, error(() => it.iterateNext())].join(' ');
    }";
    assert_eq!(js(&mut h, code), "1,t,2 true true InvalidStateError");
}

#[test]
fn a_resolver_that_changes_the_tree_is_safe() {
    let mut h = harness(TREE);
    let code = "{
      document.body.innerHTML = '<p>1</p>';
      const p = document.body.firstChild;
      const r = document.evaluate('self::h:p', p, () => { p.remove(); return 'http://www.w3.org/1999/xhtml'; }, 7);
      const again = document.evaluate('//a:b', document, () => document.evaluate('string(1)', document).stringValue, 7);
      [r.snapshotLength, r.snapshotItem(0) === p, again.snapshotLength].join(' ');
    }";
    assert_eq!(js(&mut h, code), "1 true 0");
}

#[test]
fn a_frame_of_another_origin_gives_no_node() {
    let mut h = harness("<!doctype html><iframe srcdoc='<p id=q>1</p>' sandbox='allow-scripts'></iframe>");
    h.page.pump();
    assert_eq!(js(&mut h, "try { document.evaluate('//p', frames[0].document) } catch (e) { e.name }"), "SecurityError");
    assert_eq!(js(&mut h, "try { document.evaluate('//p', frames[0]) } catch (e) { e.name }"), "TypeError");
    assert_eq!(js(&mut h, "document.evaluate('count(//iframe/node())', document, null, 1).numberValue"), "0");
}
