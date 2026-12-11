//! The nodes of the DOM tree are host objects in the heap of the engine. These tests read the number of live nodes.

use gloria::dom::{new_dom, DomTree, ShadowData};

#[test]
fn the_gc_keeps_the_document_and_collects_a_removed_tree() {
    let mut dom = gloria::html::parse("<!doctype html><body><div id=a><p>one<b>two</b></p></div><span>three</span>");
    let before = dom.live_nodes();
    dom.gc();
    assert_eq!(dom.live_nodes(), before, "the document is a root");

    // A tree that is not in the document and that nothing refers to.
    let lost = dom.create_html_element("section");
    let child = dom.create_text("text");
    dom.append_child(lost, child);
    assert_eq!(dom.live_nodes(), before + 2);
    dom.gc();
    assert_eq!(dom.live_nodes(), before);

    // A removed subtree: the `div`, the `p`, two text nodes, and the `b`.
    let div = dom.descendants(dom.document()).into_iter().find(|n| dom.attr(*n, "id") == Some("a")).expect("the div");
    dom.remove(div);
    dom.gc();
    assert_eq!(dom.live_nodes(), before - 5);
    assert_eq!(dom.text_content(dom.document()), "three");
}

#[test]
fn a_handle_keeps_the_full_tree_of_a_node() {
    let mut dom = new_dom();
    let root = dom.create_html_element("div");
    let leaf = dom.create_html_element("i");
    let middle = dom.create_html_element("p");
    dom.append_child(root, middle);
    dom.append_child(middle, leaf);
    // The handle refers to the leaf. The parent links keep the other two nodes.
    let handle = dom.root(leaf.value());
    dom.gc();
    assert_eq!(dom.live_nodes(), 4);
    assert_eq!(dom.root_of(leaf), root);
    dom.unroot(handle);
    dom.gc();
    assert_eq!(dom.live_nodes(), 1);
}

#[test]
fn a_host_keeps_its_shadow_tree_and_a_shadow_tree_keeps_its_host() {
    let mut dom = new_dom();
    let host = dom.create_html_element("div");
    let light = dom.create_html_element("b");
    dom.append_child(host, light);
    let root = dom.attach_shadow(ShadowData::new(host, true));
    let slot = dom.create_html_element("slot");
    let inner = dom.create_html_element("p");
    dom.append_child(root, slot);
    dom.append_child(root, inner);
    assert_eq!(dom.assigned_slot(light), Some(slot));
    // The document keeps a slot that waits for its `slotchange` event.
    assert_eq!(dom.take_slot_signals(), vec![slot]);
    // The document, the host, its child, the shadow root, and the two nodes of the shadow tree.
    assert_eq!(dom.live_nodes(), 6);

    // The host keeps the shadow tree.
    let handle = dom.root(host.value());
    dom.gc();
    assert_eq!(dom.live_nodes(), 6);
    assert_eq!(dom.shadow_root(host), Some(root));
    assert_eq!(dom.assigned_nodes(slot), &[light]);
    dom.unroot(handle);

    // A node of the shadow tree keeps the shadow root, the host, and the nodes of the host.
    let handle = dom.root(inner.value());
    dom.gc();
    assert_eq!(dom.live_nodes(), 6);
    assert_eq!(dom.shadow_host(root), Some(host));
    assert_eq!(dom.assigned_slot(light), Some(slot));
    dom.unroot(handle);

    // A node in a slot keeps the slot.
    let handle = dom.root(light.value());
    dom.gc();
    assert_eq!(dom.live_nodes(), 6);
    dom.unroot(handle);
    dom.gc();
    assert_eq!(dom.live_nodes(), 1);
}
