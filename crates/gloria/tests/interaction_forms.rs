//! Form submission: the entry list, the exact request for each method and encoding type, the attributes of the
//! submitter, reset, and implicit submission.

mod common;

use common::{harness, ORIGIN, PLAIN};
use gloria::forms;
use gloria::host::Request;
use gloria::net::form::{encode_multipart, name_value_pairs};

const EVERY_CONTROL: &str = "
<input name=text value='hello world'>
<input name=empty>
<input value=noname>
<input type=password name=pw value='p&amp;w'>
<input type=hidden name=h value=hid>
<input type=hidden name=_charset_>
<input type=checkbox name=c1 checked>
<input type=checkbox name=c2 value=yes checked>
<input type=checkbox name=c3>
<input type=radio name=r value=a>
<input type=radio name=r value=b checked>
<input type=number name=n value=42>
<input type=file name=upload>
<input name=off value=x disabled>
<fieldset disabled><input name=inset value=y></fieldset>
<datalist><input name=dl value=z></datalist>
<textarea name=ta>line1
line2</textarea>
<select name=s1><option value=1>one<option selected>two</select>
<select name=s2><option>first<option>second</select>
<select name=s3 multiple><option selected>a<option>b<option selected value=c>cc<option selected disabled>d</select>
<select name=s4 multiple><option>none</select>
<button name=b1 value=v1 id=b1>Go</button>
<button name=b2 value=v2 id=b2>Other</button>
<input type=submit name=sub value=Send id=sub>
<input type=image name=img id=img alt=I style='width:40px;height:20px'>
<input type=reset name=reset value=R id=reset>
<input type=button name=btn value=B id=btn>
<button type=button name=bb value=x id=bb>plain</button>";

/// The entries of `EVERY_CONTROL` without the entry of the submitter.
const PAIRS: &[(&str, &str)] = &[
    ("text", "hello world"),
    ("empty", ""),
    ("pw", "p&w"),
    ("h", "hid"),
    ("_charset_", ""),
    ("c1", "on"),
    ("c2", "yes"),
    ("r", "b"),
    ("n", "42"),
    ("upload", ""),
    ("ta", "line1\r\nline2"),
    ("s1", "two"),
    ("s2", "first"),
    ("s3", "a"),
    ("s3", "c"),
];

fn header<'a>(request: &'a Request, name: &str) -> Option<&'a str> {
    request.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

fn form_page(attributes: &str) -> common::Harness {
    let h = harness(&format!("{PLAIN}<form id=f {attributes}>{EVERY_CONTROL}</form><input name=outside value=o form=f>"));
    h.net.take_requests();
    h
}

#[test]
fn the_entry_list_has_the_successful_controls_in_tree_order() {
    let h = form_page("");
    let dom = h.page.dom();
    let pairs = |submitter: Option<&str>| name_value_pairs(&forms::entry_list(dom, h.id("f"), submitter.map(|s| h.id(s)), (3, 4)));
    let expect = |extra: &[(&str, &str)]| -> Vec<(String, String)> {
        PAIRS.iter().chain(extra).chain(&[("outside", "o")]).map(|(n, v)| (n.to_string(), v.to_string())).collect()
    };
    assert_eq!(pairs(None), expect(&[]));
    assert_eq!(pairs(Some("b1")), expect(&[("b1", "v1")]));
    assert_eq!(pairs(Some("b2")), expect(&[("b2", "v2")]));
    assert_eq!(pairs(Some("sub")), expect(&[("sub", "Send")]));
    assert_eq!(pairs(Some("img")), expect(&[("img.x", "3"), ("img.y", "4")]));
}

const ENCODED: &str = "text=hello+world&empty=&pw=p%26w&h=hid&_charset_=&c1=on&c2=yes&r=b&n=42&upload=&ta=line1%0D%0Aline2&s1=two&s2=first&s3=a&s3=c";

#[test]
fn a_get_form_puts_the_entries_into_the_query() {
    let mut h = form_page("action='/search?old=1#part'");
    h.click_id("b1");
    let requests = h.net.take_requests();
    assert_eq!(requests.len(), 1);
    let r = &requests[0];
    assert_eq!(r.method, "GET");
    // The entries replace the query of the action. The fragment stays.
    assert_eq!(r.url, format!("{ORIGIN}/search?{ENCODED}&b1=v1&outside=o#part"));
    assert!(r.body.is_empty());
    assert_eq!(header(r, "Content-Type"), None);
    assert_eq!(header(r, "Origin"), None);
    assert_eq!(header(r, "Referer"), Some("http://portal.test/"));
}

#[test]
fn a_post_form_sends_a_urlencoded_body() {
    let mut h = form_page("action=/submit method=post");
    h.page.settings_mut().user_agent = "TestAgent/1.0".to_string();
    h.page.settings_mut().accept_language = "zh-CN,zh;q=0.9".to_string();
    h.click_id("b1");
    let requests = h.net.take_requests();
    assert_eq!(requests.len(), 1);
    let r = &requests[0];
    assert_eq!(r.method, "POST");
    assert_eq!(r.url, format!("{ORIGIN}/submit"));
    assert_eq!(String::from_utf8_lossy(&r.body), format!("{ENCODED}&b1=v1&outside=o"));
    assert_eq!(
        r.headers,
        [
            ("Accept", "text/html,application/xhtml+xml,application/xml;q=0.9,image/webp,image/png,image/jpeg,*/*;q=0.8"),
            ("Accept-Language", "zh-CN,zh;q=0.9"),
            ("User-Agent", "TestAgent/1.0"),
            ("Content-Type", "application/x-www-form-urlencoded"),
            ("Origin", "http://portal.test"),
            ("Referer", "http://portal.test/"),
        ]
        .map(|(n, v)| (n.to_string(), v.to_string()))
    );
}

#[test]
fn a_multipart_form_sends_parts_with_a_boundary() {
    let mut h = form_page("action=/upload method=POST enctype=multipart/form-data");
    h.click_id("sub");
    let requests = h.net.take_requests();
    let r = &requests[0];
    assert_eq!(r.method, "POST");
    let content_type = header(r, "Content-Type").expect("a content type");
    let boundary = content_type.strip_prefix("multipart/form-data; boundary=").expect("a boundary");
    assert!(boundary.len() >= 16);
    // The submission replaced the document, so the entry list comes from a new page.
    let fresh = form_page("");
    let entries = forms::entry_list(fresh.page.dom(), fresh.id("f"), Some(fresh.id("sub")), (0, 0));
    assert_eq!(r.body, encode_multipart(&entries, boundary));
    let body = String::from_utf8_lossy(&r.body);
    assert!(body.starts_with(&format!("--{boundary}\r\nContent-Disposition: form-data; name=\"text\"\r\n\r\nhello world\r\n--{boundary}\r\n")));
    assert!(body.contains("Content-Disposition: form-data; name=\"upload\"; filename=\"\"\r\nContent-Type: application/octet-stream\r\n\r\n\r\n"));
    assert!(body.contains("name=\"ta\"\r\n\r\nline1\r\nline2\r\n"));
    assert!(body.contains("name=\"sub\"\r\n\r\nSend\r\n"));
    assert!(body.ends_with(&format!("--{boundary}--\r\n")));
}

#[test]
fn a_text_plain_form_sends_lines() {
    let mut h = harness(&format!(
        "{PLAIN}<form action=/t method=post enctype=text/plain><input name=a value='1 2'><input name=b value='x=y'><button id=go>Go</button></form>"
    ));
    h.net.take_requests();
    h.click_id("go");
    let requests = h.net.take_requests();
    assert_eq!(header(&requests[0], "Content-Type"), Some("text/plain"));
    assert_eq!(String::from_utf8_lossy(&requests[0].body), "a=1 2\r\nb=x=y\r\n");
}

#[test]
fn the_submitter_can_replace_the_action_the_method_and_the_encoding() {
    let mut h = harness(&format!(
        "{PLAIN}<form action=/a method=get target=_blank><input name=q value=1>
         <button id=plain>A</button>
         <button id=other formaction=/b formmethod=post formenctype=text/plain name=via value=b formtarget=_blank>B</button>
         <input type=image id=img name=pos alt=I formaction='/c' style='width:40px;height:20px'></form>"
    ));
    h.net.take_requests();
    h.click_id("other");
    let requests = h.net.take_requests();
    assert_eq!((requests[0].method.as_str(), requests[0].url.as_str()), ("POST", "http://portal.test/b"));
    assert_eq!(String::from_utf8_lossy(&requests[0].body), "q=1\r\nvia=b\r\n");

    // An image button sends the place of the click in its box. A target other than this page is this page.
    let mut h = harness(&format!(
        "{PLAIN}<form action=/a target=_blank><input name=q value=1><input type=image id=img name=pos alt=I formaction='/c' style='width:40px;height:20px'></form>"
    ));
    h.net.take_requests();
    let r = h.rect("img");
    h.click(r.x + 7.0, r.y + 5.0);
    assert_eq!(h.net.take_requests()[0].url, "http://portal.test/c?q=1&pos.x=7&pos.y=5");
}

#[test]
fn a_form_without_an_action_submits_to_the_url_of_the_document() {
    let mut h = common::empty();
    h.page.load_html("<form><input name=q value=new><button id=go>Go</button></form>", "http://portal.test/dir/page?old=1");
    h.settle();
    h.click_id("go");
    assert_eq!(h.net.take_requests()[0].url, "http://portal.test/dir/page?q=new");
}

#[test]
fn a_reset_button_puts_the_values_of_the_content_back() {
    let mut h = harness(&format!(
        "{PLAIN}<form><input id=t name=t value=start><textarea id=ta>first</textarea><input type=checkbox id=c checked>
         <input type=radio name=r id=r1 checked><input type=radio name=r id=r2>
         <select id=s><option>a<option selected>b<option>c</select>
         <input type=reset id=reset><input type=button id=plain value=Plain></form><input id=out value=keep>"
    ));
    h.net.take_requests();
    h.click_id("t");
    h.steps("End type:XY");
    h.click_id("ta");
    h.steps("type:more");
    h.click_id("c");
    h.click_id("r2");
    h.page.focus_element(Some(h.id("s")), true);
    h.key("Down");
    h.click_id("out");
    h.steps("End type:!");
    assert_eq!((h.value("t"), h.value("s"), h.checked("c"), h.checked("r2")), ("startXY".to_string(), "c".to_string(), false, true));
    assert_ne!(h.value("ta"), "first");
    // A button of the type `button` does nothing.
    h.click_id("plain");
    assert_eq!(h.value("t"), "startXY");
    h.click_id("reset");
    assert_eq!((h.value("t"), h.value("ta"), h.value("s")), ("start".to_string(), "first".to_string(), "b".to_string()));
    assert_eq!([h.checked("c"), h.checked("r1"), h.checked("r2")], [true, true, false]);
    // A control that is not in the form keeps its value. No request went out.
    assert_eq!(h.value("out"), "keep!");
    assert!(h.net.requests().is_empty());
}

#[test]
fn enter_in_a_one_line_field_submits_the_form() {
    // The default button submits: its entry is in the list.
    let mut h = harness(&format!(
        "{PLAIN}<form action=/a><input id=t name=t><input name=u><button name=first value=1>1</button><button name=second value=2>2</button></form>"
    ));
    h.net.take_requests();
    h.click_id("t");
    h.steps("type:x Enter");
    assert_eq!(h.net.take_requests()[0].url, "http://portal.test/a?t=x&u=&first=1");

    // A disabled default button stops the submission.
    let mut h = harness(&format!("{PLAIN}<form action=/a><input id=t name=t><button disabled>1</button><button>2</button></form>"));
    h.net.take_requests();
    h.click_id("t");
    h.key("Enter");
    assert!(h.net.requests().is_empty());

    // Without a submit button, a form with one text field submits, and a form with two text fields does not.
    let mut h = harness(&format!("{PLAIN}<form action=/one><input id=t name=t><input type=checkbox name=c checked></form>"));
    h.net.take_requests();
    h.click_id("t");
    h.key("Enter");
    assert_eq!(h.net.take_requests()[0].url, "http://portal.test/one?t=&c=on");
    let mut h = harness(&format!("{PLAIN}<form action=/two><input id=t name=t><input name=u></form>"));
    h.net.take_requests();
    h.click_id("t");
    h.key("Enter");
    assert!(h.net.requests().is_empty());

    // Enter in a text area makes a line and does not submit.
    let mut h = harness(&format!("{PLAIN}<form action=/a><textarea id=t name=t></textarea><button>Go</button></form>"));
    h.net.take_requests();
    h.click_id("t");
    h.key("Enter");
    assert!(h.net.requests().is_empty());
    assert_eq!(h.value("t"), "\n");
}
