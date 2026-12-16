//! The evaluation of an XPath expression. A node set is a list of `Item` in document order without a double entry.
//!
//! The tree does not change during an evaluation: it calls no script. `Eval::work` counts each node that the evaluation
//! visits and the bytes of the texts that it makes.

use super::*;
use crate::dom::{DomTree, NodeId, NodeKind};
use gloria_js::{JsResult, Vm};
use html5ever::Namespace;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

/// The steps between two calls of `Vm::tick`.
const PART: u64 = 1024;
/// The number of new items of a list between two checks of the memory.
const LIST_PART: usize = 4096;
const ITEM_BYTES: usize = std::mem::size_of::<Item>();

/// A node of the data model of XPath: a node of the tree, or the attribute `attr - 1` of an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Item {
    pub node: NodeId,
    pub attr: u32,
}

impl Item {
    pub(crate) fn node(node: NodeId) -> Item {
        Item { node, attr: 0 }
    }
}

#[derive(Debug)]
pub(crate) enum Val {
    Nodes(Vec<Item>),
    Number(f64),
    String(String),
    Boolean(bool),
}

/// The context of an expression: the node, its position, and the size.
#[derive(Clone, Copy)]
pub(crate) struct Context {
    pub item: Item,
    pub position: usize,
    pub size: usize,
}

pub(crate) struct Eval<'a> {
    pub vm: &'a mut Vm,
    /// The namespaces of the prefixes of the expression ("" is no namespace). The comparison of two `Namespace` values
    /// does not read their texts, which have no limit.
    pub namespaces: &'a [Namespace],
    work: u64,
    /// The bytes of the texts and of the node lists that are in memory now. An expression that gives no text and no
    /// node set sets the count back to the value at its start.
    held: usize,
}

/// The nodes of an axis, in the order of the axis: a reverse axis starts at the nearest node.
struct Nodes {
    axis: Axis,
    start: Item,
    /// The last node, or `None` before the first.
    last: Option<Item>,
    /// For `preceding`: the ancestor of the start whose siblings the walk visits.
    edge: NodeId,
    done: bool,
    /// The nodes that the walk passed on its way to the next one. `Eval::next` counts them.
    passed: u64,
}

impl Nodes {
    fn new(axis: Axis, start: Item) -> Nodes {
        Nodes { axis, start, last: None, edge: start.node, done: false, passed: 0 }
    }

    fn next(&mut self, vm: &Vm) -> Option<Item> {
        if self.done {
            return None;
        }
        let next = self.find(vm);
        self.done = next.is_none();
        self.last = next.or(self.last);
        next
    }

    fn find(&mut self, vm: &Vm) -> Option<Item> {
        let start = self.start;
        let is_attr = start.attr > 0;
        let node = |n: Option<NodeId>| n.map(Item::node);
        match (self.axis, self.last) {
            (Axis::Same | Axis::DescendantOrSelf | Axis::AncestorOrSelf, None) => Some(start),
            (Axis::Same | Axis::Parent | Axis::Namespace, _) if self.last.is_some() || self.axis == Axis::Namespace => None,
            (Axis::Parent | Axis::Ancestor, None) | (Axis::AncestorOrSelf, Some(_)) if is_attr && self.last.is_none_or(|l| l.attr > 0) => Some(Item::node(start.node)),
            (Axis::Parent | Axis::Ancestor, None) => node(vm.parent(start.node)),
            (Axis::Ancestor | Axis::AncestorOrSelf, Some(last)) => node(vm.parent(last.node)),
            (Axis::Attribute, last) => {
                if is_attr {
                    return None;
                }
                let attrs = &vm.element(start.node)?.attrs;
                let from = last.map_or(0, |l| l.attr as usize);
                // A namespace declaration is not an attribute (XPath 1.0, section 5.3).
                let at = attrs.iter().skip(from).position(|a| a.name.ns != html5ever::ns!(xmlns))?;
                Some(Item { node: start.node, attr: (from + at + 1) as u32 })
            }
            (Axis::Following, None) if is_attr => {
                // The nodes after an attribute start with the children of its element.
                let first = vm.first_child(start.node);
                node(first.or_else(|| next_after(vm, start.node, &mut self.passed)))
            }
            (Axis::Following, None) => node(next_after(vm, start.node, &mut self.passed)),
            (Axis::Following, Some(last)) => node(vm.first_child(last.node).or_else(|| next_after(vm, last.node, &mut self.passed))),
            (Axis::Preceding, last) => {
                let mut cur = last.map_or(start.node, |l| l.node);
                loop {
                    if let Some(mut n) = vm.prev_sibling(cur) {
                        while let Some(c) = vm.last_child(n) {
                            self.passed += 1;
                            n = c;
                        }
                        return Some(Item::node(n));
                    }
                    let parent = vm.parent(cur)?;
                    if Some(parent) != vm.parent(self.edge) {
                        return Some(Item::node(parent));
                    }
                    // An ancestor is not in the axis.
                    self.passed += 1;
                    self.edge = parent;
                    cur = parent;
                }
            }
            // An attribute has no children and no siblings.
            _ if is_attr => None,
            (Axis::Child, None) => node(vm.first_child(start.node)),
            (Axis::Child, Some(last)) | (Axis::FollowingSibling, Some(last)) => node(vm.next_sibling(last.node)),
            (Axis::FollowingSibling, None) => node(vm.next_sibling(start.node)),
            (Axis::PrecedingSibling, last) => node(vm.prev_sibling(last.map_or(start.node, |l| l.node))),
            (Axis::Descendant | Axis::DescendantOrSelf, last) => node(vm.next_in_tree(start.node, last.map_or(start.node, |l| l.node), false)),
            (Axis::Same | Axis::Parent | Axis::Namespace, _) => None,
        }
    }
}

/// The next node in document order that is not below `n`.
fn next_after(vm: &Vm, n: NodeId, passed: &mut u64) -> Option<NodeId> {
    let mut cur = n;
    loop {
        if let Some(s) = vm.next_sibling(cur) {
            return Some(s);
        }
        *passed += 1;
        cur = vm.parent(cur)?;
    }
}

fn compare(op: Op, a: f64, b: f64) -> bool {
    match op {
        Op::Less => a < b,
        Op::LessEqual => a <= b,
        Op::Greater => a > b,
        Op::GreaterEqual => a >= b,
        Op::NotEqual => a != b,
        _ => a == b,
    }
}

/// Two values are equal if `op` is `=`, and different if it is `!=`.
fn same(op: Op, equal: bool) -> bool {
    equal == (op == Op::Equal)
}

fn truth(v: &Val) -> bool {
    match v {
        Val::Nodes(list) => !list.is_empty(),
        Val::Number(n) => *n != 0.0 && !n.is_nan(),
        Val::String(s) => !s.is_empty(),
        Val::Boolean(b) => *b,
    }
}

fn round(n: f64) -> f64 {
    if n.fract() == 0.0 || !n.is_finite() {
        return n;
    }
    let down = n.floor();
    let r = if n - down >= 0.5 { down + 1.0 } else { down };
    // The result is -0 from -0.5 to 0.
    if r == 0.0 { r.copysign(n) } else { r }
}

impl<'a> Eval<'a> {
    pub(crate) fn new(vm: &'a mut Vm, namespaces: &'a [Namespace]) -> Eval<'a> {
        Eval { vm, namespaces, work: 0, held: 0 }
    }

    /// Counts visited nodes as steps of the task.
    fn work(&mut self, n: u64) -> JsResult<()> {
        self.work += n;
        if self.work >= PART {
            self.vm.tick(std::mem::take(&mut self.work))?;
        }
        Ok(())
    }

    /// The end of the evaluation: counts the rest of the work.
    pub(crate) fn finish(self) -> JsResult<()> {
        self.vm.tick(self.work)
    }

    /// A text or a list with this number of bytes is in memory now.
    fn hold(&mut self, bytes: usize) -> JsResult<()> {
        self.held += bytes;
        self.work(bytes as u64 / crate::js::BYTES_PER_STEP)?;
        self.room()
    }

    /// The memory of the evaluation must fit below the heap limit. Many small texts and lists need much memory too.
    fn room(&mut self) -> JsResult<()> {
        self.vm.heap_room(self.held, "The XPath expression needs too much memory")
    }

    /// The next node of an axis. Each node on the way is a step.
    fn next(&mut self, nodes: &mut Nodes) -> JsResult<Option<Item>> {
        let item = nodes.next(self.vm);
        self.work(1 + std::mem::take(&mut nodes.passed))?;
        Ok(item)
    }

    pub(crate) fn eval(&mut self, e: &Expr, cx: Context) -> JsResult<Val> {
        self.vm.check_stack()?;
        // A long expression has many operators and long texts, and a predicate evaluates it for each node.
        self.work(1 + if let Expr::String(s) = e { s.len() as u64 / crate::js::BYTES_PER_STEP } else { 0 })?;
        let held = self.held;
        let v = self.value(e, cx)?;
        self.held = held
            + match &v {
                Val::Nodes(list) => list.len() * ITEM_BYTES,
                Val::String(s) => s.len(),
                _ => 0,
            };
        if self.held > held {
            self.room()?;
        }
        Ok(v)
    }

    fn value(&mut self, e: &Expr, cx: Context) -> JsResult<Val> {
        Ok(match e {
            Expr::Or(list) => {
                for e in list {
                    if self.test(e, cx)? {
                        return Ok(Val::Boolean(true));
                    }
                }
                Val::Boolean(false)
            }
            Expr::And(list) => {
                for e in list {
                    if !self.test(e, cx)? {
                        return Ok(Val::Boolean(false));
                    }
                }
                Val::Boolean(true)
            }
            Expr::Chain(first, rest) => {
                let held = self.held;
                let mut left = self.eval(first, cx)?;
                for (op, e) in rest {
                    let right = self.eval(e, cx)?;
                    left = self.binary(*op, left, right)?;
                    self.held = held;
                }
                left
            }
            Expr::Negative(e, odd) => {
                let n = self.eval(e, cx)?;
                let n = self.number(n)?;
                Val::Number(if *odd { -n } else { n })
            }
            Expr::Union(list) => {
                let mut out = Vec::new();
                for e in list {
                    if let Val::Nodes(mut more) = self.eval(e, cx)? {
                        out.append(&mut more);
                    }
                }
                Val::Nodes(self.sort(out)?)
            }
            Expr::Path { from, root, steps } => Val::Nodes(self.path(from.as_deref(), *root, steps, cx, false)?),
            Expr::Filter(e, predicates) => {
                let Val::Nodes(mut list) = self.eval(e, cx)? else { return Ok(Val::Nodes(Vec::new())) };
                for p in predicates {
                    list = self.filter(list, p)?;
                }
                Val::Nodes(list)
            }
            Expr::String(s) => Val::String(s.clone()),
            Expr::Number(n) => Val::Number(*n),
            Expr::Call(f, args) => self.call(*f, args, cx)?,
        })
    }

    /// The boolean value of an expression. A path stops at the first node.
    fn test(&mut self, e: &Expr, cx: Context) -> JsResult<bool> {
        let held = self.held;
        let v = if let Expr::Path { from, root, steps } = e {
            self.vm.check_stack()?;
            self.work(1)?;
            !self.path(from.as_deref(), *root, steps, cx, true)?.is_empty()
        } else {
            truth(&self.eval(e, cx)?)
        };
        self.held = held;
        Ok(v)
    }

    // ---- Location paths ----

    /// The nodes of a location path. `any`: one node is sufficient.
    fn path(&mut self, from: Option<&Expr>, root: bool, steps: &[Step], cx: Context, any: bool) -> JsResult<Vec<Item>> {
        let mut nodes = match from {
            Some(e) => match self.eval(e, cx)? {
                Val::Nodes(list) => list,
                _ => Vec::new(),
            },
            None if root => {
                let mut top = cx.item.node;
                while let Some(p) = self.vm.parent(top) {
                    self.work(1)?;
                    top = p;
                }
                vec![Item::node(top)]
            }
            None => vec![cx.item],
        };
        for (i, step) in steps.iter().enumerate() {
            if nodes.is_empty() {
                break;
            }
            nodes = self.step(nodes, step, any && i + 1 == steps.len())?;
        }
        Ok(nodes)
    }

    /// The nodes of one step for the context nodes `from`, which are in document order.
    ///
    /// Each usual step visits a node one time, also for many context nodes: without a position in a predicate, the walk
    /// of an axis stops where the walk of another context node was before.
    fn step(&mut self, mut from: Vec<Item>, step: &Step, any: bool) -> JsResult<Vec<Item>> {
        let many = from.len() > 1;
        let free = many && !step.predicates.iter().any(|p| p.position);
        if free && step.axis == Axis::Following {
            // The node that ends first: the nodes after it are the nodes after each other one too.
            let mut first = from[0];
            for &next in &from[1..] {
                if !self.contains(first, next)? {
                    break;
                }
                first = next;
            }
            from = vec![first];
        }
        if free && step.axis == Axis::Preceding {
            from.drain(..from.len() - 1);
        }
        let reverse = matches!(step.axis, Axis::Ancestor | Axis::AncestorOrSelf | Axis::Preceding | Axis::PrecedingSibling);
        if step.axis == Axis::PrecedingSibling {
            from.reverse();
        }
        let many = from.len() > 1;
        // The nodes that a walk visited, for the axes that give one node for two context nodes.
        let stops = free && matches!(step.axis, Axis::Ancestor | Axis::AncestorOrSelf | Axis::FollowingSibling | Axis::PrecedingSibling);
        let below = free && matches!(step.axis, Axis::Descendant | Axis::DescendantOrSelf);
        let mut visited: HashSet<Item> = HashSet::new();
        let mut covered: Option<Item> = None;
        let sorted = !many
            || match step.axis {
                Axis::Same | Axis::Attribute | Axis::Namespace => true,
                Axis::Descendant => below,
                // An attribute gives itself, and the nodes below its element can be in the list before it.
                Axis::DescendantOrSelf => below && from.iter().all(|i| i.attr == 0),
                Axis::Parent => from.iter().all(|i| i.attr > 0),
                Axis::Child => self.is_flat(&from)?,
                _ => false,
            };
        let mut out = Vec::new();
        // The node test can read each byte of the name for each node.
        let test_work = if let Test::Name { local: Some(l), .. } = &step.test { l.len() as u64 / crate::js::BYTES_PER_STEP } else { 0 };
        // The items that `held` has, and the length of the list that asks for the removal of the double entries.
        let (mut counted_out, mut most) = (0usize, 4 * LIST_PART);
        for &start in &from {
            if below && start.attr == 0 {
                // A context node in the subtree of the one before it gives no other node.
                if let Some(c) = covered {
                    if self.contains(c, start)? {
                        continue;
                    }
                }
                covered = Some(start);
            }
            // Two context nodes can give the same node. The list stays smaller than two times the number of the nodes.
            if !sorted && out.len() >= most {
                self.work(out.len() as u64)?;
                out.sort_unstable();
                out.dedup();
                most = most.max(out.len() * 2);
                let gone = counted_out.saturating_sub(out.len());
                counted_out -= gone;
                self.held -= gone * ITEM_BYTES;
            }
            let mut nodes = Nodes::new(step.axis, start);
            if step.predicates.iter().any(|p| p.last) {
                let held = self.held;
                let (mut list, mut counted) = (Vec::new(), 0);
                while let Some(item) = self.next(&mut nodes)? {
                    self.work(test_work)?;
                    if self.matches(item, step) {
                        list.push(item);
                        self.grow(list.len(), &mut counted)?;
                    }
                }
                for p in &step.predicates {
                    list = self.filter(list, p)?;
                }
                self.held = held;
                out.append(&mut list);
                self.grow(out.len() + visited.len(), &mut counted_out)?;
                continue;
            }
            // The position of the last node for each predicate.
            self.work(step.predicates.len() as u64 / 8)?;
            let mut positions = vec![0; step.predicates.len()];
            'walk: while let Some(item) = self.next(&mut nodes)? {
                self.work(test_work)?;
                if stops && !visited.insert(item) {
                    break;
                }
                if !self.matches(item, step) {
                    continue;
                }
                let mut end = false;
                for (p, position) in step.predicates.iter().zip(&mut positions) {
                    *position += 1;
                    if let Some(index) = p.index {
                        end |= *position as f64 >= index;
                    }
                    if !self.accepts(p, Context { item, position: *position, size: 0 })? {
                        if end {
                            break 'walk;
                        }
                        continue 'walk;
                    }
                }
                out.push(item);
                self.grow(out.len() + visited.len(), &mut counted_out)?;
                if any {
                    return Ok(out);
                }
                if end {
                    break;
                }
            }
        }
        if !many {
            if reverse {
                out.reverse();
            }
            return Ok(out);
        }
        if sorted {
            out.dedup();
            return Ok(out);
        }
        self.sort(out)
    }

    /// A list has `len` items now, and `held` has `counted` of them.
    fn grow(&mut self, len: usize, counted: &mut usize) -> JsResult<()> {
        let new = len.saturating_sub(*counted);
        if new >= LIST_PART {
            *counted = len;
            self.hold(new * ITEM_BYTES)?;
        }
        Ok(())
    }

    /// The nodes of a list for which a predicate is true. The positions are the places in the list.
    fn filter(&mut self, list: Vec<Item>, p: &Predicate) -> JsResult<Vec<Item>> {
        let size = list.len();
        let mut out = Vec::new();
        for (i, item) in list.into_iter().enumerate() {
            self.work(1)?;
            if self.accepts(p, Context { item, position: i + 1, size })? {
                out.push(item);
            }
        }
        Ok(out)
    }

    fn accepts(&mut self, p: &Predicate, cx: Context) -> JsResult<bool> {
        if let Some(index) = p.index {
            self.work(1)?;
            return Ok(cx.position as f64 == index);
        }
        if p.expr.kind() == Type::Number {
            let Val::Number(n) = self.eval(&p.expr, cx)? else { return Ok(false) };
            return Ok(cx.position as f64 == n);
        }
        self.test(&p.expr, cx)
    }

    /// The node test of a step. In an HTML document, a name without a prefix is the name of an HTML element (HTML Standard,
    /// "Interactions with XPath and XSLT"), and the names of HTML elements match without the case of ASCII letters. The name
    /// of an attribute of such an element matches in lower case, as `getAttribute` reads it. Chrome has the same rules.
    fn matches(&self, item: Item, step: &Step) -> bool {
        let vm = &*self.vm;
        let Test::Name { prefix, local } = &step.test else {
            let kind = vm.kind(item.node);
            return match &step.test {
                Test::Node => true,
                _ if item.attr > 0 => false,
                Test::Text => kind == NodeKind::Text,
                Test::Comment => kind == NodeKind::Comment,
                Test::Instruction(target) => kind == NodeKind::ProcessingInstruction && target.as_deref().is_none_or(|t| vm.pi_target(item.node) == Some(t)),
                Test::Name { .. } => false,
            };
        };
        let Some(e) = vm.element(item.node) else { return false };
        // `None`: the test has no prefix.
        let wanted = prefix.map(|i| self.namespaces.get(i).cloned().unwrap_or_default());
        let in_html = || vm.doc_data(vm.document_of(item.node)).html;
        let html = e.name.ns == html5ever::ns!(html);
        if step.axis == Axis::Attribute {
            let Some(a) = e.attrs.get((item.attr as usize).wrapping_sub(1)) else { return false };
            let Some(l) = local else { return wanted.is_none_or(|ns| ns == a.name.ns) };
            let name: &str = &a.name.local;
            return match wanted {
                Some(ns) => ns == a.name.ns && name == l,
                None if !a.name.ns.is_empty() || !name.eq_ignore_ascii_case(l) => false,
                None if html && in_html() => !name.bytes().any(|b| b.is_ascii_uppercase()),
                None => name == l,
            };
        }
        if item.attr > 0 {
            return false;
        }
        let Some(l) = local else { return wanted.is_none_or(|ns| ns == e.name.ns) };
        let name: &str = &e.name.local;
        if !name.eq_ignore_ascii_case(l) {
            return false;
        }
        match wanted {
            Some(ns) => ns == e.name.ns && (name == l || (html && in_html())),
            None if html => in_html(),
            None => e.name.ns.is_empty() && name == l && !in_html(),
        }
    }

    /// True if `b`, which is after `a` in document order, is below `a`.
    fn contains(&mut self, a: Item, b: Item) -> JsResult<bool> {
        if a.attr > 0 {
            return Ok(false);
        }
        let mut cur = Some(b.node);
        while let Some(n) = cur {
            self.work(1)?;
            if n == a.node {
                return Ok(true);
            }
            cur = self.vm.parent(n);
        }
        Ok(false)
    }

    /// True if no node of a list in document order is below another one. Then the children of the nodes, one list after
    /// the other, are in document order.
    fn is_flat(&mut self, list: &[Item]) -> JsResult<bool> {
        for pair in list.windows(2) {
            // Two children of one parent are the usual case.
            if self.vm.parent(pair[0].node) != self.vm.parent(pair[1].node) && self.contains(pair[0], pair[1])? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Puts the nodes of one tree into document order, and removes the double entries. The function walks the smallest
    /// subtree that contains the nodes.
    fn sort(&mut self, mut list: Vec<Item>) -> JsResult<Vec<Item>> {
        self.work(list.len() as u64)?;
        list.sort_unstable();
        list.dedup();
        if list.len() < 2 || list[0].node == list[list.len() - 1].node {
            return Ok(list);
        }
        // The path of the first node, from the node to the root. `top` is the index of the common ancestor.
        let mut path = HashMap::new();
        let mut chain = Vec::new();
        let mut cur = Some(list[0].node);
        while let Some(n) = cur {
            self.work(1)?;
            path.insert(n, chain.len());
            chain.push(n);
            cur = self.vm.parent(n);
        }
        let mut top = 0;
        let mut seen = HashSet::new();
        for item in &list {
            let mut cur = Some(item.node);
            while let Some(n) = cur {
                self.work(1)?;
                if let Some(i) = path.get(&n) {
                    top = top.max(*i);
                    break;
                }
                if !seen.insert(n) {
                    break;
                }
                cur = self.vm.parent(n);
            }
        }
        // The places of each node in the list: the node and its attributes are together.
        let mut places: HashMap<NodeId, (usize, usize)> = HashMap::new();
        for (i, item) in list.iter().enumerate() {
            places.entry(item.node).or_insert((i, i)).1 = i + 1;
        }
        let mut out = Vec::with_capacity(list.len());
        let mut cur = Some(chain[top]);
        while let Some(n) = cur {
            self.work(1)?;
            if let Some((from, to)) = places.get(&n) {
                out.extend_from_slice(&list[*from..*to]);
                if out.len() == list.len() {
                    break;
                }
            }
            cur = self.vm.next_in_tree(chain[top], n, false);
        }
        Ok(out)
    }

    // ---- Values ----

    /// The attribute of an item, if the item is not a node of the tree.
    fn attribute(&self, item: Item) -> Option<&crate::dom::Attr> {
        self.vm.element(item.node)?.attrs.get((item.attr as usize).checked_sub(1)?)
    }

    /// The string-value of a node (section 5). It counts in `held` until the caller gives it back with `release`.
    pub(crate) fn text_of(&mut self, item: Item) -> JsResult<String> {
        let mut out = String::new();
        if item.attr > 0 {
            out.push_str(self.attribute(item).map_or("", |a| &a.value));
        } else if let Some(t) = self.vm.text(item.node) {
            out.push_str(t);
        } else {
            let mut cur = self.vm.first_child(item.node);
            while let Some(n) = cur {
                if self.vm.kind(n) == NodeKind::Text {
                    let bytes = self.vm.text(n).map_or(0, str::len);
                    self.hold(bytes)?;
                    out.push_str(self.vm.text(n).unwrap_or(""));
                }
                self.work(1)?;
                cur = self.vm.next_in_tree(item.node, n, false);
            }
            return Ok(out);
        }
        self.hold(out.len())?;
        Ok(out)
    }

    /// The text of `text_of` or of `string` goes away.
    fn release(&mut self, text: &str) {
        self.held = self.held.saturating_sub(text.len());
    }

    pub(crate) fn string(&mut self, v: Val) -> JsResult<String> {
        let s = match v {
            Val::Nodes(list) => return list.first().map_or(Ok(String::new()), |i| self.text_of(*i)),
            Val::Number(n) => number_text(n),
            Val::String(s) => s,
            Val::Boolean(b) => b.to_string(),
        };
        self.hold(s.len())?;
        Ok(s)
    }

    pub(crate) fn boolean(&self, v: &Val) -> bool {
        truth(v)
    }

    pub(crate) fn number(&mut self, v: Val) -> JsResult<f64> {
        Ok(match v {
            Val::Number(n) => n,
            Val::Boolean(b) => f64::from(b),
            v => {
                let s = self.string(v)?;
                self.release(&s);
                number_of(&s)
            }
        })
    }

    fn number_at(&mut self, item: Item) -> JsResult<f64> {
        let s = self.text_of(item)?;
        self.release(&s);
        Ok(number_of(&s))
    }

    fn binary(&mut self, op: Op, left: Val, right: Val) -> JsResult<Val> {
        let arithmetic: fn(f64, f64) -> f64 = match op {
            Op::Add => |a, b| a + b,
            Op::Subtract => |a, b| a - b,
            Op::Multiply => |a, b| a * b,
            Op::Divide => |a, b| a / b,
            Op::Modulo => |a, b| a % b,
            _ => return Ok(Val::Boolean(self.relation(op, left, right)?)),
        };
        Ok(Val::Number(arithmetic(self.number(left)?, self.number(right)?)))
    }

    /// The comparisons (section 3.4).
    fn relation(&mut self, op: Op, left: Val, right: Val) -> JsResult<bool> {
        let equality = matches!(op, Op::Equal | Op::NotEqual);
        match (left, right) {
            (Val::Nodes(a), Val::Nodes(b)) if equality => self.sets_relate(op, a, b),
            (Val::Nodes(a), Val::Nodes(b)) => {
                // `a < b` is true for two nodes if it is true for the smallest number of one set and the largest of the other.
                let less = matches!(op, Op::Less | Op::LessEqual);
                let (a, b) = (self.extreme(a, !less)?, self.extreme(b, less)?);
                Ok(a.zip(b).is_some_and(|(a, b)| compare(op, a, b)))
            }
            (Val::Nodes(a), b @ Val::Boolean(_)) => self.relation(op, Val::Boolean(!a.is_empty()), b),
            (a @ Val::Boolean(_), Val::Nodes(b)) => self.relation(op, a, Val::Boolean(!b.is_empty())),
            (Val::Nodes(a), b) => self.set_relates(op, a, b, false),
            (a, Val::Nodes(b)) => self.set_relates(op, b, a, true),
            (a, b) if !equality => Ok(compare(op, self.number(a)?, self.number(b)?)),
            (a @ Val::Boolean(_), b) | (a, b @ Val::Boolean(_)) => Ok(same(op, truth(&a) == truth(&b))),
            (a @ Val::Number(_), b) | (a, b @ Val::Number(_)) => Ok(compare(op, self.number(a)?, self.number(b)?)),
            (a, b) => {
                let (a, b) = (self.string(a)?, self.string(b)?);
                self.release(&a);
                self.release(&b);
                Ok(same(op, a == b))
            }
        }
    }

    /// The comparison of a node set with a number or with a string. `swapped`: the value is the left operand.
    fn set_relates(&mut self, op: Op, list: Vec<Item>, value: Val, swapped: bool) -> JsResult<bool> {
        let text = match &value {
            Val::String(s) if matches!(op, Op::Equal | Op::NotEqual) => Some(s.clone()),
            _ => None,
        };
        let number = if text.is_some() { 0.0 } else { self.number(value)? };
        for item in list {
            let found = match &text {
                Some(t) => {
                    let s = self.text_of(item)?;
                    self.release(&s);
                    same(op, s == *t)
                }
                None => {
                    let n = self.number_at(item)?;
                    if swapped { compare(op, number, n) } else { compare(op, n, number) }
                }
            };
            if found {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `a = b` or `a != b` for two node sets. The work is the sum of the two sizes.
    fn sets_relate(&mut self, op: Op, a: Vec<Item>, b: Vec<Item>) -> JsResult<bool> {
        if a.is_empty() || b.is_empty() {
            return Ok(false);
        }
        let held = self.held;
        if op == Op::NotEqual {
            // All texts are equal, or a pair is different.
            let first = self.text_of(a[0])?;
            for item in b.into_iter().chain(a.into_iter().skip(1)) {
                let s = self.text_of(item)?;
                self.release(&s);
                if s != first {
                    self.held = held;
                    return Ok(true);
                }
            }
            self.held = held;
            return Ok(false);
        }
        let (small, large) = if a.len() < b.len() { (a, b) } else { (b, a) };
        let mut texts = HashSet::new();
        for item in small {
            let s = self.text_of(item)?;
            if texts.contains(&s) {
                self.release(&s);
            } else {
                texts.insert(s);
            }
        }
        for item in large {
            let s = self.text_of(item)?;
            self.release(&s);
            if texts.contains(&s) {
                self.held = held;
                return Ok(true);
            }
        }
        self.held = held;
        Ok(false)
    }

    /// The largest or the smallest number of a node set, without NaN.
    fn extreme(&mut self, list: Vec<Item>, largest: bool) -> JsResult<Option<f64>> {
        let mut out: Option<f64> = None;
        let better = if largest { Ordering::Greater } else { Ordering::Less };
        for item in list {
            let n = self.number_at(item)?;
            if !n.is_nan() && out.is_none_or(|o| n.partial_cmp(&o) == Some(better)) {
                out = Some(n);
            }
        }
        Ok(out)
    }

    // ---- The core functions (section 4) ----

    fn call(&mut self, f: Function, args: &[Expr], cx: Context) -> JsResult<Val> {
        use Function::*;
        Ok(match f {
            Last => Val::Number(cx.size as f64),
            Position => Val::Number(cx.position as f64),
            True => Val::Boolean(true),
            False => Val::Boolean(false),
            Boolean => Val::Boolean(self.test(&args[0], cx)?),
            Not => Val::Boolean(!self.test(&args[0], cx)?),
            Count => match self.eval(&args[0], cx)? {
                Val::Nodes(list) => Val::Number(list.len() as f64),
                _ => Val::Number(f64::NAN),
            },
            Sum => {
                let mut sum = 0.0;
                if let Val::Nodes(list) = self.eval(&args[0], cx)? {
                    for item in list {
                        sum += self.number_at(item)?;
                    }
                }
                Val::Number(sum)
            }
            Id => Val::Nodes(self.by_id(&args[0], cx)?),
            LocalName | NamespaceUri | Name => {
                let item = match args.first() {
                    None => Some(cx.item),
                    Some(e) => match self.eval(e, cx)? {
                        Val::Nodes(list) => list.first().copied(),
                        _ => None,
                    },
                };
                let name = item.map_or_else(std::string::String::new, |i| self.name_of(i, f));
                self.hold(name.len())?;
                self.release(&name);
                Val::String(name)
            }
            Lang => {
                let wanted = self.argument(args, 0, cx)?;
                self.release(&wanted);
                Val::Boolean(self.in_language(cx.item.node, &wanted)?)
            }
            Number | Floor | Ceiling | Round => {
                let v = match args.first() {
                    Some(e) => self.eval(e, cx)?,
                    None => Val::Nodes(vec![cx.item]),
                };
                let n = self.number(v)?;
                Val::Number(match f {
                    Floor => n.floor(),
                    Ceiling => n.ceil(),
                    Round => round(n),
                    _ => n,
                })
            }
            _ => self.text_call(f, args, cx)?,
        })
    }

    /// The string value of an argument, or of the context node if there is no argument.
    fn argument(&mut self, args: &[Expr], i: usize, cx: Context) -> JsResult<String> {
        match args.get(i) {
            Some(e) => {
                let v = self.eval(e, cx)?;
                self.string(v)
            }
            None => self.text_of(cx.item),
        }
    }

    /// The functions of strings.
    fn text_call(&mut self, f: Function, args: &[Expr], cx: Context) -> JsResult<Val> {
        use Function::*;
        let held = self.held;
        let first = self.argument(args, 0, cx)?;
        let out = match f {
            String => Val::String(first),
            Concat => {
                let mut out = first;
                for i in 1..args.len() {
                    out.push_str(&self.argument(args, i, cx)?);
                }
                Val::String(out)
            }
            StringLength => Val::Number(first.chars().count() as f64),
            NormalizeSpace => {
                let mut out = std::string::String::with_capacity(first.len());
                for word in first.split(is_space).filter(|w| !w.is_empty()) {
                    if !out.is_empty() {
                        out.push(' ');
                    }
                    out.push_str(word);
                }
                Val::String(out)
            }
            Substring => {
                // The character at the position `p` is in the result if `p >= round(start)` and `p < round(start) + round(length)`.
                let v = self.eval(&args[1], cx)?;
                let start = round(self.number(v)?);
                let end = match args.get(2) {
                    Some(e) => {
                        let v = self.eval(e, cx)?;
                        start + round(self.number(v)?)
                    }
                    None => f64::INFINITY,
                };
                let keep = |p: usize| p as f64 >= start && (p as f64) < end;
                Val::String(first.chars().enumerate().filter(|(i, _)| keep(i + 1)).map(|(_, c)| c).collect())
            }
            _ => {
                let second = self.argument(args, 1, cx)?;
                match f {
                    StartsWith => Val::Boolean(first.starts_with(&*second)),
                    Contains => Val::Boolean(first.contains(&*second)),
                    SubstringBefore => Val::String(first.split_once(&*second).map_or("", |p| p.0).to_string()),
                    SubstringAfter => Val::String(first.split_once(&*second).map_or("", |p| p.1).to_string()),
                    _ => {
                        let third = self.argument(args, 2, cx)?;
                        let mut to = third.chars();
                        let mut map = HashMap::new();
                        for c in second.chars() {
                            let t = to.next();
                            map.entry(c).or_insert(t);
                        }
                        let out: std::string::String = first.chars().filter_map(|c| map.get(&c).copied().unwrap_or(Some(c))).collect();
                        self.hold(out.len())?;
                        Val::String(out)
                    }
                }
            }
        };
        self.held = held;
        Ok(out)
    }

    fn name_of(&self, item: Item, f: Function) -> String {
        let name = match self.attribute(item) {
            Some(a) => &a.name,
            None => match self.vm.element(item.node) {
                Some(e) => &e.name,
                // The name of a processing instruction is its target.
                None if f != Function::NamespaceUri => return self.vm.pi_target(item.node).unwrap_or("").to_string(),
                None => return String::new(),
            },
        };
        match (f, &name.prefix) {
            (Function::NamespaceUri, _) => name.ns.to_string(),
            (Function::Name, Some(p)) => format!("{p}:{}", name.local),
            _ => name.local.to_string(),
        }
    }

    /// `id()`: the elements with the ids of a list. Only a document and a shadow tree have ids.
    fn by_id(&mut self, e: &Expr, cx: Context) -> JsResult<Vec<Item>> {
        let held = self.held;
        let mut texts = Vec::new();
        match self.eval(e, cx)? {
            Val::Nodes(list) => {
                for item in list {
                    texts.push(self.text_of(item)?);
                }
            }
            v => texts.push(self.string(v)?),
        }
        let mut root = cx.item.node;
        while let Some(p) = self.vm.parent(root) {
            self.work(1)?;
            root = p;
        }
        let mut out = Vec::new();
        if self.vm.kind(root) == NodeKind::Document || self.vm.is_shadow_root_node(root) {
            let mut ids: Vec<&str> = texts.iter().flat_map(|t| t.split(is_space)).filter(|id| !id.is_empty()).collect();
            ids.sort_unstable();
            ids.dedup();
            // A document has a table of its ids. A shadow tree has none: one walk finds all ids.
            if ids.len() > 1 && self.vm.kind(root) != NodeKind::Document {
                let mut found = HashSet::new();
                let mut cur = self.vm.first_child(root);
                while let Some(n) = cur {
                    self.work(1)?;
                    if let Some(id) = self.vm.element(n).and_then(|e| e.id()).filter(|id| ids.binary_search(id).is_ok()) {
                        if found.insert(id.to_string()) {
                            out.push(Item::node(n));
                        }
                    }
                    cur = self.vm.next_in_tree(root, n, false);
                }
            } else {
                for id in ids {
                    self.work(1)?;
                    out.extend(crate::dom::id_element(self.vm, root, id)?.map(Item::node));
                }
            }
        }
        self.held = held;
        self.sort(out)
    }

    /// `lang()`: the `xml:lang` attribute of the nearest element that has one.
    fn in_language(&mut self, node: NodeId, wanted: &str) -> JsResult<bool> {
        let mut cur = Some(node);
        while let Some(n) = cur {
            // The search for the attribute reads the list of the attributes.
            self.work(1 + self.vm.element(n).map_or(0, |e| e.attrs.len() as u64 / 4))?;
            let lang = self.vm.element(n).and_then(|e| e.attr_ns("http://www.w3.org/XML/1998/namespace", "lang"));
            if let Some(lang) = lang {
                let start = lang.get(..wanted.len()).is_some_and(|s| s.eq_ignore_ascii_case(wanted));
                return Ok(start && matches!(lang.as_bytes().get(wanted.len()), None | Some(b'-')));
            }
            cur = self.vm.parent(n);
        }
        Ok(false)
    }
}
