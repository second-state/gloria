//! Read the metadata at the top of a test file: the YAML inside `/*--- ... ---*/`.
//!
//! This code reads only the keys that the test runner needs. It skips all other keys and their multi-line content.

/// The error that a negative test expects.
#[derive(Debug, Clone, PartialEq)]
pub struct Negative {
    /// `parse`, `resolution`, or `runtime`.
    pub phase: String,
    /// The name of the error constructor.
    pub type_name: String,
}

/// The metadata of one test.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Metadata {
    pub flags: Vec<String>,
    pub includes: Vec<String>,
    pub features: Vec<String>,
    pub negative: Option<Negative>,
}

impl Metadata {
    pub fn has_flag(&self, flag: &str) -> bool {
        self.flags.iter().any(|f| f == flag)
    }
}

/// The three keys whose value is a list.
#[derive(Clone, Copy)]
enum ListKey {
    Flags,
    Includes,
    Features,
}

/// The key that the parser is inside.
enum Current {
    /// Not inside a key that we read. Skip all indented lines.
    Other,
    /// Inside a list in the `- a` style.
    Block(ListKey),
    /// Inside a multi-line `[a, b]`. The string is the part read so far.
    Inline(ListKey, String),
    Negative,
}

fn list_key(key: &str) -> Option<ListKey> {
    match key {
        "flags" => Some(ListKey::Flags),
        "includes" => Some(ListKey::Includes),
        "features" => Some(ListKey::Features),
        _ => None,
    }
}

fn slot(meta: &mut Metadata, key: ListKey) -> &mut Vec<String> {
    match key {
        ListKey::Flags => &mut meta.flags,
        ListKey::Includes => &mut meta.includes,
        ListKey::Features => &mut meta.features,
    }
}

/// Remove the `# comment` at the end of the line, the white space at both ends, and the quotes.
fn clean(value: &str) -> &str {
    let value = match value.find(" #") {
        Some(i) => &value[..i],
        None => value,
    };
    value.trim().trim_matches(|c| c == '"' || c == '\'')
}

/// Split the items inside `[a, b]`.
fn push_inline(list: &mut Vec<String>, text: &str) {
    let inner = text.trim().trim_start_matches('[');
    let inner = inner.split(']').next().unwrap_or("");
    for item in inner.split(',') {
        let item = clean(item);
        if !item.is_empty() {
            list.push(item.to_string());
        }
    }
}

/// Read the metadata from the source of a test. Return an empty value when there is no metadata.
pub fn parse(source: &str) -> Metadata {
    let mut meta = Metadata::default();
    let Some(start) = source.find("/*---") else {
        return meta;
    };
    let body = &source[start + 5..];
    let Some(end) = body.find("---*/") else {
        return meta;
    };
    let mut current = Current::Other;
    let mut phase = None;
    let mut type_name = None;

    // A test file can use a lone carriage return as its line terminator.
    for raw in body[..end].split(['\n', '\r']) {
        if let Current::Inline(key, mut text) = current {
            text.push_str(raw);
            if raw.contains(']') {
                push_inline(slot(&mut meta, key), &text);
                current = Current::Other;
            } else {
                current = Current::Inline(key, text);
            }
            continue;
        }
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let indented = raw.starts_with([' ', '\t']);
        let is_item = line == "-" || line.starts_with("- ");
        if indented || is_item {
            match current {
                Current::Block(key) => {
                    if let Some(item) = line.strip_prefix("- ") {
                        slot(&mut meta, key).push(clean(item).to_string());
                    }
                }
                Current::Negative => {
                    if let Some((k, v)) = line.split_once(':') {
                        match k.trim() {
                            "phase" => phase = Some(clean(v).to_string()),
                            "type" => type_name = Some(clean(v).to_string()),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        // A line with no indent starts a new key.
        current = Current::Other;
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if key == "negative" {
            current = Current::Negative;
        } else if let Some(key) = list_key(key) {
            if value.starts_with('[') {
                if value.contains(']') {
                    push_inline(slot(&mut meta, key), value);
                } else {
                    current = Current::Inline(key, value.to_string());
                }
            } else if clean(value).is_empty() {
                current = Current::Block(key);
            } else {
                slot(&mut meta, key).push(clean(value).to_string());
            }
        }
    }
    if let (Some(phase), Some(type_name)) = (phase, type_name) {
        meta.negative = Some(Negative { phase, type_name });
    }
    meta
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strs(list: &[String]) -> Vec<&str> {
        list.iter().map(String::as_str).collect()
    }

    #[test]
    fn no_metadata() {
        assert_eq!(parse("var x = 1;"), Metadata::default());
        assert_eq!(parse("/*--- flags: [raw]"), Metadata::default());
    }

    #[test]
    fn inline_list() {
        let m = parse(
            "// copyright\n/*---\nesid: sec-x\nflags: [onlyStrict, async]\nincludes: [a.js, \"b.js\"]\nfeatures: [Symbol]\n---*/\n",
        );
        assert_eq!(strs(&m.flags), ["onlyStrict", "async"]);
        assert_eq!(strs(&m.includes), ["a.js", "b.js"]);
        assert_eq!(strs(&m.features), ["Symbol"]);
        assert!(m.has_flag("async"));
        assert!(!m.has_flag("raw"));
        assert_eq!(m.negative, None);
    }

    #[test]
    fn block_list() {
        let m = parse("/*---\nincludes:\n  - a.js\n  - b.js\nflags:\n- module\nfeatures:\n  - x # comment\n---*/");
        assert_eq!(strs(&m.includes), ["a.js", "b.js"]);
        assert_eq!(strs(&m.flags), ["module"]);
        assert_eq!(strs(&m.features), ["x"]);
    }

    #[test]
    fn multi_line_inline_list() {
        let m = parse("/*---\nfeatures: [a,\n  b,\n  c]\nflags: [raw]\n---*/");
        assert_eq!(strs(&m.features), ["a", "b", "c"]);
        assert_eq!(strs(&m.flags), ["raw"]);
    }

    #[test]
    fn empty_list() {
        let m = parse("/*---\nflags: []\nincludes: [ ]\n---*/");
        assert!(m.flags.is_empty());
        assert!(m.includes.is_empty());
    }

    #[test]
    fn negative() {
        let m = parse("/*---\nnegative:\n  phase: parse\n  type: SyntaxError\nflags: [module]\n---*/");
        assert_eq!(
            m.negative,
            Some(Negative { phase: "parse".into(), type_name: "SyntaxError".into() })
        );
        assert_eq!(strs(&m.flags), ["module"]);
    }

    #[test]
    fn skips_multi_line_text() {
        let src = "/*---\ndescription: |\n  flags: [raw]\n  - not a list\n  negative:\n    phase: parse\ninfo: >\n  includes: [x.js]\n\n  type: Error\nflags: [noStrict]\n---*/";
        let m = parse(src);
        assert_eq!(strs(&m.flags), ["noStrict"]);
        assert!(m.includes.is_empty());
        assert_eq!(m.negative, None);
    }

    #[test]
    fn accepts_crlf() {
        let m = parse("/*---\r\nflags: [onlyStrict]\r\nnegative:\r\n  phase: runtime\r\n  type: TypeError\r\n---*/\r\n");
        assert_eq!(strs(&m.flags), ["onlyStrict"]);
        assert_eq!(m.negative.unwrap().type_name, "TypeError");
    }
}
