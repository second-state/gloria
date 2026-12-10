//! The first use of Gloria: a user signs in on the login page of a network. The page is the page of the reference
//! backend. The network is a script.

mod common;

use gloria::dom::DomTree;
use common::{empty, ORIGIN};
use gloria::dom::ElementState;
use gloria::host::ScriptedResponse;
use gloria::input::{EnterKeyHint, TextInputKind};
use gloria::navigate::PageEvent;

const LOGIN: &str = include_str!("../../gloria-ref/pages/login.html");
const WELCOME: &str = include_str!("../../gloria-ref/pages/welcome.html");

#[test]
fn a_user_signs_in() {
    let mut h = empty();
    let login = format!("{ORIGIN}/login.html");
    let welcome = format!("{ORIGIN}/welcome.html");
    h.net.respond("GET", &login, ScriptedResponse::html(LOGIN).header("Set-Cookie", "visit=1; Path=/"));
    h.net.respond(
        "POST",
        &welcome,
        ScriptedResponse::redirect(302, "/welcome.html").header("Set-Cookie", "session=tok123; Path=/; HttpOnly; SameSite=Lax"),
    );
    h.net.respond("GET", &welcome, ScriptedResponse::html(WELCOME));
    h.page.navigate(&login);
    h.settle();
    assert_eq!(h.page.title(), "Sign in to the network");
    assert_eq!(h.page.text_input_state(), None);
    h.net.take_requests();
    h.page.take_events();

    let named = |h: &common::Harness, name: &str| {
        let dom = h.page.dom();
        dom.descendants(dom.document()).into_iter().find(|n| dom.attr(*n, "name") == Some(name)).expect("a control")
    };
    let (user, code) = (named(&h, "user"), named(&h, "code"));

    // A touch on the email field: the field has the focus, and the host learns that it must show a keyboard.
    let r = h.page.dom().layout_rect(user).expect("a box");
    h.clock.advance(1000.0);
    h.down(r.x + 30.0, r.y + r.height / 2.0);
    h.up(r.x + 30.0, r.y + r.height / 2.0);
    assert_eq!(h.page.focused(), Some(user));
    assert!(h.page.dom().state(user).contains(ElementState::FOCUS));
    assert!(h.page.take_events().contains(&PageEvent::TextInputChanged));
    let state = h.page.text_input_state().expect("the state of the email field");
    assert_eq!((state.kind, state.enter_key_hint), (TextInputKind::Email, EnterKeyHint::Go));
    assert!(h.caret().is_some());

    h.text("li@example.com");
    h.key("Tab");
    assert_eq!(h.page.focused(), Some(code));
    assert_eq!(h.page.text_input_state().map(|s| s.kind), Some(TextInputKind::Password));
    h.text("secret12");
    assert!(h.texts().contains(&"\u{2022}".repeat(8)));
    assert!(!h.texts().iter().any(|t| t.contains("secret12")));

    h.key("Enter");
    let requests = h.net.take_requests();
    assert_eq!(requests.len(), 2, "{requests:?}");
    let post = &requests[0];
    assert_eq!((post.method.as_str(), post.url.as_str()), ("POST", welcome.as_str()));
    assert_eq!(String::from_utf8_lossy(&post.body), "user=li%40example.com&code=secret12&remember=on&duration=24+hours&t=on");
    let header = |r: &gloria::host::Request, name: &str| r.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone());
    assert_eq!(header(post, "Content-Type").as_deref(), Some("application/x-www-form-urlencoded"));
    assert_eq!(header(post, "Origin").as_deref(), Some(ORIGIN));
    assert_eq!(header(post, "Referer").as_deref(), Some(login.as_str()));
    assert_eq!(header(post, "Cookie").as_deref(), Some("visit=1"));
    // The page follows the redirect with GET. The cookie of the redirect response is in the request.
    let get = &requests[1];
    assert_eq!((get.method.as_str(), get.url.as_str()), ("GET", welcome.as_str()));
    assert!(get.body.is_empty());
    assert_eq!(header(get, "Cookie").as_deref(), Some("visit=1; session=tok123"));

    assert_eq!(h.page.url(), welcome);
    assert_eq!(h.page.title(), "You are connected");
    assert!(h.texts().iter().any(|t| t.contains("connected")));
    assert_eq!(h.page.focused(), None);
    assert_eq!(h.page.text_input_state(), None);
    let events = h.page.take_events();
    assert!(events.contains(&PageEvent::Redirected { from: welcome.clone(), to: welcome.clone() }));
    assert!(events.contains(&PageEvent::NavigationCommitted { url: welcome.clone(), status: 200 }));
    assert!(events.contains(&PageEvent::TitleChanged { title: "You are connected".to_string() }));
    // The keyboard goes away with the document.
    assert!(events.contains(&PageEvent::TextInputChanged));
    assert_eq!(h.page.history(), (vec![login.as_str(), welcome.as_str()], 1));
}

#[test]
fn an_empty_field_stops_the_sign_in() {
    let mut h = empty();
    let login = format!("{ORIGIN}/login.html");
    h.net.respond("GET", &login, ScriptedResponse::html(LOGIN));
    h.page.navigate(&login);
    h.settle();
    h.net.take_requests();
    // Tab goes to the email field, then to the access code. Enter there finds the empty email field.
    h.steps("Tab Tab type:secret12 Enter");
    assert!(h.net.requests().is_empty());
    let dom = h.page.dom();
    let user = dom.descendants(dom.document()).into_iter().find(|n| dom.attr(*n, "name") == Some("user"));
    assert_eq!(h.page.focused(), user);
    assert_eq!(h.page.validation_message().map(|(_, m)| m), Some("Fill in this field."));
}
