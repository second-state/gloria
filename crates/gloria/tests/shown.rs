//! The content of a page as simple HTML (`Page::shown_html`).

mod common;

use common::{empty, harness};
use gloria::shown::ShownHtml;

fn shown(body: &str) -> String {
    let h = harness(&format!("<!DOCTYPE html><title>t</title><body>{body}"));
    let r = h.page.shown_html(1 << 20);
    assert!(r.complete, "{body}");
    // The `body` and the `html` element are blocks.
    r.html.strip_prefix("<div><div>").and_then(|t| t.strip_suffix("</div></div>")).unwrap_or_else(|| panic!("{}", r.html)).to_string()
}

#[test]
fn the_structure_of_the_page_stays() {
    let cases = [
        ("<h2 class=x>a</h2><p>b <b>c</b></p>", "<h2>a</h2><p>b c</p>"),
        ("<ul><li>a<li>b</ul>", "<ul><li>a</li><li>b</li></ul>"),
        ("<table><tr><th>a<td>b</table>", "<table><tbody><tr><th>a</th><td>b</td></tr></tbody></table>"),
        ("<a href='/x?a=1&b=2'>a</a>", "<a href=\"http://portal.test/x?a=1&amp;b=2\">a</a>"),
        ("<a href='javascript:go()'>a</a><a>b</a>", "ab"),
        ("<a href=/x aria-label=Home><svg><text>s</text></svg></a>", "<a href=\"http://portal.test/x\" aria-label=\"Home\"></a>"),
        ("<img alt='a \"b\"'><img src=x>", "<img alt=\"a &quot;b&quot;\">"),
        ("<p>1 &lt; 2 &amp; 3</p>", "<p>1 &lt; 2 &amp; 3</p>"),
        ("<nav>a</nav><main>b</main><div role=navigation>c</div>", "<nav>a</nav><main>b</main><div role=\"navigation\">c</div>"),
        ("<div role=heading aria-level=3>a</div><div role=heading aria-level=99>b</div>", "<h3>a</h3><h6>b</h6>"),
        // A box that the style makes a block is a block, and a block that the style puts in the line is not.
        ("<span style='display:block'>a</span><div style='display:inline'>b</div>", "<div>a</div>b"),
        ("<div style='display:flex'><span>a</span><span>b</span></div>", "<div><div>a</div><div>b</div></div>"),
        ("<pre>a\n  b</pre><div style='white-space:pre-wrap'>a\nb</div>", "<pre>a\n  b</pre><div>a<br>b</div>"),
    ];
    for (body, want) in cases {
        assert_eq!(shown(body), want, "{body}");
    }
}

#[test]
fn text_that_does_not_show_is_not_in_the_result() {
    let cases = [
        ("a<p style='display:none'>x</p>", "a"),
        ("<style>.h{display:none}</style>a<b class=h>x</b>", "a"),
        ("a<b style='visibility:hidden'>x<i style='visibility:visible'>b</i></b>", "ab"),
        ("a<b hidden>x</b><script>1</script><noscript>x</noscript><template>x</template><!--x-->", "a"),
        ("<details><summary>a</summary>x</details>", "<div><summary>a</summary></div>"),
        ("<details open><summary>a</summary>b</details>", "<div><summary>a</summary>b</div>"),
        ("<div style='content-visibility:hidden'>x</div>a", "a"),
        ("<b style='-webkit-text-security:disc'>key</b>", "\u{2022}\u{2022}\u{2022}"),
        ("<iframe srcdoc=x></iframe><canvas>x</canvas><video>x</video>a", "a"),
    ];
    for (body, want) in cases {
        assert_eq!(shown(body), want, "{body}");
    }
}

/// The result has the names of the controls, and never their values.
#[test]
fn a_control_has_a_name_and_no_value() {
    let cases = [
        ("<button>Go</button><input type=submit><input type=button value=Stop>", "<button>Go</button><button>Submit</button><button>Stop</button>"),
        ("<span role=button>Go</span>", "<button>Go</button>"),
        ("<button aria-label=Close><svg></svg></button>", "<button aria-label=\"Close\"></button>"),
        ("<input type=password value=secret placeholder=Key>", "<input type=\"password\" aria-label=\"Key\">"),
        ("<input value=secret name=user>", "<input type=\"text\" aria-label=\"user\">"),
        ("<label for=a>Mail  address</label><input id=a type=email value=secret>", "Mail  address<input type=\"email\" aria-label=\"Mail address\">"),
        ("<label>All <input type=checkbox></label>", "All <input type=\"checkbox\" aria-label=\"All\">"),
        ("<textarea title=Note>secret</textarea>", "<textarea aria-label=\"Note\"></textarea>"),
        ("<select name=s><option>x</select><input type=hidden name=x>", "<select aria-label=\"s\"></select>"),
    ];
    for (body, want) in cases {
        assert_eq!(shown(body), want, "{body}");
    }
}

#[test]
fn the_result_has_what_a_script_made() {
    assert_eq!(shown("<div id=app>Loading</div><script>document.getElementById('app').innerHTML = '<h1>News</h1><a href=a>one</a>'</script>"), "<div><h1>News</h1><a href=\"http://portal.test/a\">one</a></div>");
    // The flat tree: the shadow tree of a host with the nodes in its slots, also of a closed one.
    let code = "<x-a>in<b slot=no>x</b></x-a><script>document.querySelector('x-a').attachShadow({mode: 'closed'}).innerHTML = '<p>before <slot></slot></p>'</script>";
    assert_eq!(shown(code), "<p>before in</p>");
}

#[test]
fn the_base_url_of_the_document_counts() {
    let h = harness("<!DOCTYPE html><base href='http://other.test/dir/'><a href=x>a</a>");
    assert!(h.page.shown_html(1000).html.contains("http://other.test/dir/x"));
}

#[test]
fn the_result_has_a_limit_and_stays_balanced() {
    let h = harness(&format!("<!DOCTYPE html><ul>{}</ul>", "<li><p>word</p>".repeat(10_000)));
    let ShownHtml { html, complete } = h.page.shown_html(5000);
    assert!(!complete && (5000..5100).contains(&html.len()), "{}", html.len());
    for tag in ["ul", "li", "p", "div"] {
        assert_eq!(html.matches(&format!("<{tag}>")).count(), html.matches(&format!("</{tag}>")).count(), "{tag}");
    }
}

/// The work grows with the size of the page, also for a deep tree and for many controls in one label.
#[test]
fn a_hostile_page_costs_little() {
    let many = format!("<label>{}{}</label>", "long ".repeat(20_000), "<input>".repeat(1000));
    let same = format!("{}{}", "<label for=a>x</label>".repeat(1000), "<input id=a>".repeat(1000));
    let deep = "<div>".repeat(5000);
    for body in [many, same, deep] {
        let h = harness(&format!("<!DOCTYPE html>{body}"));
        let start = std::time::Instant::now();
        h.page.shown_html(1 << 22);
        assert!(start.elapsed().as_secs() < 2, "{:?}", start.elapsed());
    }
}

#[test]
fn a_page_without_a_document_gives_nothing() {
    let mut h = empty();
    h.page.pump();
    assert_eq!(h.page.shown_html(1000).html.replace("<div>", "").replace("</div>", ""), "");
}
