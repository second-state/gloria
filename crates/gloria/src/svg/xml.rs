//! A small reader of XML for SVG files. It makes the tree of the elements. It keeps the text
//! of `style` elements and the text nodes in `text` elements.
//!
//! The reader has no recursion. It reads elements, attributes, CDATA sections, the five predefined entities,
//! numeric character references, and the entities that the internal subset of the document type declares with
//! a literal value (some drawing programs write the names of namespaces this way). The value of an entity is
//! text: the reader does not parse it again, so an entity cannot make more entities.

use super::{Node, Tree};

/// The largest number of elements of a document.
pub const MAX_NODES: usize = 100_000;
/// The largest number of elements around an element.
pub const MAX_DEPTH: usize = 512;
/// The largest number of attributes of one element. The reader compares the names of the attributes of an element with
/// one another.
const MAX_ATTRIBUTES: usize = 256;
const MAX_ENTITIES: usize = 64;
const MAX_ENTITY_LENGTH: usize = 1024;
/// The largest number of bytes that the entities of a document put into its text. A reference has fewer bytes than
/// the value of its entity.
const MAX_ENTITY_BYTES: usize = 1024 * 1024;
/// The white space of XML (`S`, XML 1.0, section 2.3).
const XML_SPACE: [char; 4] = [' ', '\t', '\n', '\r'];

struct Reader<'a> {
    s: &'a str,
    i: usize,
    entities: Vec<(&'a str, &'a str)>,
    /// The number of bytes that the entities can still put into the text.
    entity_room: usize,
}

impl<'a> Reader<'a> {
    fn rest(&self) -> &'a str {
        &self.s[self.i..]
    }

    fn eat(&mut self, text: &str) -> bool {
        let found = self.rest().starts_with(text);
        if found {
            self.i += text.len();
        }
        found
    }

    fn skip_space(&mut self) {
        self.i += self.rest().len() - self.rest().trim_start_matches(XML_SPACE).len();
    }

    /// Skips the text up to and with `end`.
    fn skip_past(&mut self, end: &str) -> Option<&'a str> {
        let at = self.rest().find(end)?;
        let text = &self.rest()[..at];
        self.i += at + end.len();
        Some(text)
    }

    fn name(&mut self) -> Option<&'a str> {
        let rest = self.rest();
        let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '-' | '.') || !c.is_ascii())).unwrap_or(rest.len());
        if end == 0 {
            return None;
        }
        self.i += end;
        Some(&rest[..end])
    }

    /// Replaces the references of a piece of text.
    fn unescape(&mut self, text: &str) -> Option<String> {
        if !text.contains('&') {
            return Some(text.to_string());
        }
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(at) = rest.find('&') {
            out.push_str(&rest[..at]);
            rest = &rest[at + 1..];
            let end = rest.find(';')?;
            let name = &rest[..end];
            rest = &rest[end + 1..];
            match name {
                "amp" => out.push('&'),
                "lt" => out.push('<'),
                "gt" => out.push('>'),
                "quot" => out.push('"'),
                "apos" => out.push('\''),
                _ => {
                    if let Some(number) = name.strip_prefix('#') {
                        let code = match number.strip_prefix(['x', 'X']) {
                            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                            None => number.parse().ok()?,
                        };
                        out.push(char::from_u32(code)?);
                    } else {
                        let value = self.entities.iter().find(|e| e.0 == name)?.1;
                        self.entity_room = self.entity_room.checked_sub(value.len())?;
                        out.push_str(value);
                    }
                }
            }
        }
        out.push_str(rest);
        Some(out)
    }

    /// Reads the document type declaration after `<!DOCTYPE`. It keeps the entities with a literal value.
    fn doctype(&mut self) -> Option<()> {
        loop {
            let rest = self.rest();
            let at = rest.find(['[', '>', '"', '\''])?;
            self.i += at + 1;
            match rest.as_bytes()[at] {
                b'>' => return Some(()),
                b'"' => drop(self.skip_past("\"")?),
                b'\'' => drop(self.skip_past("'")?),
                _ => break,
            }
        }
        // The internal subset.
        loop {
            self.skip_space();
            if self.eat("]") {
                self.skip_space();
                return self.eat(">").then_some(());
            } else if self.eat("<!--") {
                self.skip_past("-->")?;
            } else if self.eat("<!ENTITY") {
                self.skip_space();
                let name = self.name();
                self.skip_space();
                let quote = self.rest().chars().next()?;
                if let (Some(name), '"' | '\'') = (name, quote) {
                    self.i += 1;
                    let value = self.skip_past(if quote == '"' { "\"" } else { "'" })?;
                    if self.entities.len() < MAX_ENTITIES && value.len() <= MAX_ENTITY_LENGTH && !value.contains(['&', '<']) {
                        self.entities.push((name, value));
                    }
                }
                self.skip_past(">")?;
            } else if self.eat("<") {
                // Another declaration. A quote can have `>` in it.
                loop {
                    let rest = self.rest();
                    let at = rest.find(['>', '"', '\''])?;
                    self.i += at + 1;
                    match rest.as_bytes()[at] {
                        b'>' => break,
                        b'"' => drop(self.skip_past("\"")?),
                        _ => drop(self.skip_past("'")?),
                    }
                }
            } else if self.eat("%") {
                self.skip_past(";")?;
            } else {
                return None;
            }
        }
    }
}

/// Adds a text node to an element. `None`: the document has too many nodes.
fn add_text(nodes: &mut Vec<Node>, parent: u32, text: &str) -> Option<()> {
    if nodes.len() >= MAX_NODES {
        return None;
    }
    let id = nodes.len() as u32;
    nodes[parent as usize].children.push(id);
    nodes.push(Node::of_text(text));
    Some(())
}

/// An element that shows no text has a text. Only `:empty` reads this.
fn note_text(node: &mut Node) {
    if node.text.is_empty() {
        node.text.push(' ');
    }
}

/// Parses a document. Returns `None` if the text is not well-formed, if it has too many elements, or if they
/// nest too deep. The name of an element or an attribute keeps its prefix.
pub fn parse(text: &str) -> Option<Tree> {
    let mut r = Reader { s: text.strip_prefix('\u{FEFF}').unwrap_or(text), i: 0, entities: Vec::new(), entity_room: MAX_ENTITY_BYTES };
    let mut nodes: Vec<Node> = Vec::new();
    // The elements whose end tags did not come yet.
    let mut open: Vec<u32> = Vec::new();
    let mut done = false;
    // The number of open elements around the outermost open `text` element.
    let mut text_at: Option<usize> = None;
    loop {
        // Text up to the next tag.
        let rest = r.rest();
        let Some(at) = rest.find('<') else {
            if !rest.trim_matches(XML_SPACE).is_empty() {
                return None;
            }
            break;
        };
        let text = &rest[..at];
        r.i += at;
        match open.last() {
            Some(&parent) if nodes[parent as usize].keeps_text() => {
                let text = r.unescape(text)?;
                nodes[parent as usize].text.push_str(&text);
            }
            Some(&parent) if text_at.is_some() && !text.is_empty() => add_text(&mut nodes, parent, &r.unescape(text)?)?,
            None if !text.trim_matches(XML_SPACE).is_empty() => return None,
            Some(&parent) if !text.is_empty() => note_text(&mut nodes[parent as usize]),
            _ => {}
        }
        if r.eat("<!--") {
            r.skip_past("-->")?;
        } else if r.eat("<![CDATA[") {
            let data = r.skip_past("]]>")?;
            match open.last() {
                Some(&parent) if nodes[parent as usize].keeps_text() => nodes[parent as usize].text.push_str(data),
                Some(&parent) if text_at.is_some() => add_text(&mut nodes, parent, data)?,
                Some(&parent) => note_text(&mut nodes[parent as usize]),
                None => return None,
            }
        } else if r.eat("<?") {
            r.skip_past("?>")?;
        } else if r.eat("<!DOCTYPE") {
            if !nodes.is_empty() {
                return None;
            }
            r.doctype()?;
        } else if r.eat("</") {
            let name = r.name()?;
            r.skip_space();
            if !r.eat(">") {
                return None;
            }
            let node = open.pop()?;
            if &*nodes[node as usize].name != name {
                return None;
            }
            if text_at == Some(open.len()) {
                text_at = None;
            }
            done = open.is_empty();
        } else {
            r.i += 1;
            let name = r.name()?;
            // A document has one root element.
            if done || nodes.len() >= MAX_NODES || open.len() >= MAX_DEPTH {
                return None;
            }
            let mut node = Node::new(name);
            let closed = loop {
                let had_space = r.rest().starts_with([' ', '\t', '\n', '\r']);
                r.skip_space();
                if r.eat("/>") {
                    break true;
                } else if r.eat(">") {
                    break false;
                }
                if !had_space {
                    return None;
                }
                let attr = r.name()?;
                r.skip_space();
                if !r.eat("=") {
                    return None;
                }
                r.skip_space();
                let quote = if r.eat("\"") { "\"" } else if r.eat("'") { "'" } else { return None };
                let value = r.skip_past(quote)?;
                if value.contains('<') || node.attrs.len() >= MAX_ATTRIBUTES || node.attr(attr).is_some() {
                    return None;
                }
                let value = r.unescape(value)?;
                node.attrs.push((attr.into(), value.into()));
            };
            let id = nodes.len() as u32;
            if let Some(&parent) = open.last() {
                nodes[parent as usize].children.push(id);
            }
            nodes.push(node);
            if closed {
                done = open.is_empty();
            } else {
                if name == "text" && text_at.is_none() {
                    text_at = Some(open.len());
                }
                open.push(id);
            }
        }
    }
    (done && open.is_empty()).then_some(Tree { nodes })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_entities_and_the_attributes_have_limits() {
        let entities = |n: usize| parse(&format!("<!DOCTYPE svg [<!ENTITY a '{}'>]><svg b='{}'/>", "x".repeat(1024), "&a;".repeat(n)));
        assert_eq!(entities(1024).unwrap().nodes[0].attr("b").map(str::len), Some(1024 * 1024));
        assert!(entities(1025).is_none());
        let attributes = |n: usize| parse(&format!("<svg{}/>", (0..n).map(|i| format!(" a{i}=''")).collect::<String>()));
        assert!(attributes(MAX_ATTRIBUTES).is_some() && attributes(MAX_ATTRIBUTES + 1).is_none());
    }

    #[test]
    fn elements_and_attributes() {
        let tree = parse("<?xml version='1.0'?>\n<!-- a --><svg width=\"10\" a:b='x &amp; &#65;&#x42;'><g><path d='M0 0'/></g><rect/></svg>\n").unwrap();
        let names: Vec<&str> = tree.nodes.iter().map(|n| &*n.name).collect();
        assert_eq!(names, ["svg", "g", "path", "rect"]);
        assert_eq!(tree.nodes[0].children, [1, 3]);
        assert_eq!(tree.nodes[1].children, [2]);
        assert_eq!(tree.nodes[0].attr("width"), Some("10"));
        assert_eq!(tree.nodes[0].attr("a:b"), Some("x & AB"));
        assert_eq!(tree.nodes[2].attr("d"), Some("M0 0"));
    }

    #[test]
    fn style_text_and_cdata() {
        let tree = parse("<svg><style>a &gt; b<![CDATA[ .c<d ]]></style><title>no</title></svg>").unwrap();
        assert_eq!(tree.nodes[1].text, "a > b .c<d ");
        // Not the text, but the fact that there is one.
        assert_eq!(tree.nodes[2].text, " ");
    }

    #[test]
    fn entities_of_the_internal_subset() {
        let text = "<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"x>y.dtd\" [\n<!ENTITY ns_svg \"http://www.w3.org/2000/svg\">\n<!ENTITY bad \"&ns_svg;&ns_svg;\">\n<!ELEMENT a (b)>\n]>\n<svg xmlns=\"&ns_svg;\"/>";
        let tree = parse(text).unwrap();
        assert_eq!(tree.nodes[0].attr("xmlns"), Some("http://www.w3.org/2000/svg"));
        // An entity whose value has a reference is not kept, so its use is an error.
        assert!(parse(&text.replace("&ns_svg;\"/>", "&bad;\"/>")).is_none());
        assert!(parse("<!DOCTYPE svg><svg/>").is_some());
    }

    #[test]
    fn text_that_is_not_well_formed() {
        for bad in ["", "text", "<svg>", "<svg></g>", "<svg><g></svg>", "<svg a=1/>", "<svg a='1' a='2'/>", "<svg/><svg/>", "<svg a='&nope;'/>", "<svg/>x", "<svg a='1'b='2'/>", "<svg><!-- </svg>"] {
            assert!(parse(bad).is_none(), "{bad}");
        }
        assert!(parse("\u{FEFF}<svg/>").is_some());
    }

    #[test]
    fn limits() {
        let deep = format!("{}{}", "<g>".repeat(MAX_DEPTH + 1), "</g>".repeat(MAX_DEPTH + 1));
        assert!(parse(&deep).is_none());
        let deep = format!("{}{}", "<g>".repeat(MAX_DEPTH), "</g>".repeat(MAX_DEPTH));
        assert!(parse(&deep).is_some());
        let wide = format!("<svg>{}</svg>", "<g/>".repeat(MAX_NODES));
        assert!(parse(&wide).is_none());
    }
}
