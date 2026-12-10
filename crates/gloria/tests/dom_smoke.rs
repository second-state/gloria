//! A first check of the bindings: a script reads the tree, changes it, and gets events and timers.

use gloria::host::{FixedText, NoNetwork, StdClock, TestEntropy};
use gloria::page::{Hosts, LogLevel, Page, Viewport};

fn page(html: &str) -> Page {
    let hosts = Hosts::new(Box::new(FixedText::new()), Box::new(NoNetwork::new()), Box::new(StdClock::new()), Box::new(TestEntropy::new()));
    let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    page.load_html(html, "http://example.test/dir/page.html");
    page.pump();
    page
}

fn log(page: &mut Page) -> Vec<String> {
    page.take_log().into_iter().map(|e| format!("{}{}", if e.level == LogLevel::Error { "ERROR " } else { "" }, e.text)).collect()
}

#[test]
fn a_script_reads_and_changes_the_tree() {
    let mut p = page(
        r#"<!doctype html><title>T</title><body><p id=a class="x y">one</p>
        <script>
          const a = document.getElementById('a');
          console.log(a.tagName, a.className, a.textContent, document.title, a instanceof HTMLParagraphElement);
          a.classList.add('z');
          const d = document.createElement('div');
          d.innerHTML = '<b>bold</b> text';
          document.body.append(d, 'tail');
          console.log(a.className, d.firstChild.nodeName, document.body.lastChild.data, document.querySelectorAll('b').length);
          console.log(location.href, document.readyState, a.offsetWidth > 0);
          document.addEventListener('DOMContentLoaded', () => console.log('dcl', document.readyState));
          window.onload = () => console.log('load', document.readyState);
          setTimeout(() => console.log('timer'), 0);
          Promise.resolve().then(() => console.log('micro'));
          undefinedFunction();
        </script>"#,
    );
    assert_eq!(
        log(&mut p),
        [
            "P x y one T true",
            "x y z B tail 1",
            "http://example.test/dir/page.html loading true",
            "ERROR Uncaught ReferenceError: undefinedFunction is not defined (http://example.test/dir/page.html:15:11)",
            "micro",
            "dcl interactive",
            "load complete",
            "timer",
        ]
    );
}
