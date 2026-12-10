//! Unicode locale identifiers (UTS 35, part 1): the parser, the canonical form, and the likely subtags.
//!
//! This file does not use the heap. The alias data is in `alias_tables.rs`.

use super::alias_tables::*;

/// A parsed locale identifier. The subtags have their canonical case.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Tag {
    /// Lower case. `und` when the tag gives no language.
    pub language: String,
    /// Title case.
    pub script: Option<String>,
    /// Upper case, or three digits.
    pub region: Option<String>,
    pub variants: Vec<String>,
    /// The attributes of the `-u-` extension.
    pub attributes: Vec<String>,
    /// The keywords of the `-u-` extension. An empty value is the value `true`.
    pub keywords: Vec<(String, String)>,
    /// The `-t-` extension: the language part and the fields.
    pub tlang: Option<Box<Tag>>,
    pub tfields: Vec<(String, String)>,
    /// The other extensions: the singleton and the text after it.
    pub other: Vec<(char, String)>,
    /// The text after `-x-`.
    pub private: Option<String>,
}

fn alpha(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_alphabetic())
}

fn alnum(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// `unicode_language_subtag`: 2 or 3 letters, or 5 to 8 letters.
pub fn is_language(s: &str) -> bool {
    alpha(s) && matches!(s.len(), 2 | 3 | 5..=8)
}

pub fn is_script(s: &str) -> bool {
    alpha(s) && s.len() == 4
}

pub fn is_region(s: &str) -> bool {
    (alpha(s) && s.len() == 2) || (s.len() == 3 && s.bytes().all(|b| b.is_ascii_digit()))
}

pub fn is_variant(s: &str) -> bool {
    alnum(s) && (matches!(s.len(), 5..=8) || (s.len() == 4 && s.as_bytes()[0].is_ascii_digit()))
}

/// The `type` production of a keyword value: one or more subtags of 3 to 8 characters.
pub fn is_type(s: &str) -> bool {
    !s.is_empty() && s.split('-').all(|p| alnum(p) && matches!(p.len(), 3..=8))
}

fn title(s: &str) -> String {
    let mut out = s.to_ascii_lowercase();
    out[..1].make_ascii_uppercase();
    out
}

/// Parse `language[-script][-region][-variant]*` from `subtags[i..]`. The subtags are in lower case.
fn parse_langid(subtags: &[&str], mut i: usize) -> Option<(Tag, usize)> {
    let mut tag = Tag::default();
    if !is_language(subtags.get(i)?) {
        return None;
    }
    tag.language = subtags[i].to_string();
    i += 1;
    if let Some(s) = subtags.get(i).filter(|s| is_script(s)) {
        tag.script = Some(title(s));
        i += 1;
    }
    if let Some(s) = subtags.get(i).filter(|s| is_region(s)) {
        tag.region = Some(s.to_ascii_uppercase());
        i += 1;
    }
    while let Some(s) = subtags.get(i).filter(|s| is_variant(s)) {
        if tag.variants.iter().any(|v| v == s) {
            return None;
        }
        tag.variants.push(s.to_string());
        i += 1;
    }
    Some((tag, i))
}

impl Tag {
    /// Parse a locale identifier. `None` means that the text is not structurally valid (ECMA-402, IsStructurallyValidLanguageTag).
    pub fn parse(text: &str) -> Option<Tag> {
        if !text.is_ascii() {
            return None;
        }
        let lower = text.to_ascii_lowercase();
        let subtags: Vec<&str> = lower.split('-').collect();
        if subtags.iter().any(|s| s.is_empty() || s.len() > 8 || !alnum(s)) {
            return None;
        }
        let (mut tag, mut i) = parse_langid(&subtags, 0)?;
        let mut seen: Vec<char> = Vec::new();
        let n = subtags.len();
        while i < n {
            if subtags[i].len() != 1 {
                return None;
            }
            let c = subtags[i].as_bytes()[0] as char;
            if seen.contains(&c) {
                return None;
            }
            seen.push(c);
            i += 1;
            let start = i;
            match c {
                'u' => {
                    while i < n && subtags[i].len() >= 3 {
                        if !tag.attributes.iter().any(|a| a == subtags[i]) {
                            tag.attributes.push(subtags[i].to_string());
                        }
                        i += 1;
                    }
                    while i < n && subtags[i].len() == 2 && subtags[i].as_bytes()[1].is_ascii_alphabetic() {
                        let key = subtags[i];
                        i += 1;
                        let from = i;
                        while i < n && subtags[i].len() >= 3 {
                            i += 1;
                        }
                        // A second keyword with the same key is ignored.
                        if !tag.keywords.iter().any(|(k, _)| k == key) {
                            tag.keywords.push((key.to_string(), subtags[from..i].join("-")));
                        }
                    }
                    if i == start {
                        return None;
                    }
                }
                't' => {
                    if i < n && is_language(subtags[i]) {
                        let (lang, next) = parse_langid(&subtags, i)?;
                        tag.tlang = Some(Box::new(lang));
                        i = next;
                    }
                    while i < n && subtags[i].len() == 2 && subtags[i].as_bytes()[0].is_ascii_alphabetic() && subtags[i].as_bytes()[1].is_ascii_digit() {
                        let key = subtags[i];
                        i += 1;
                        let from = i;
                        while i < n && subtags[i].len() >= 3 {
                            i += 1;
                        }
                        if i == from || tag.tfields.iter().any(|(k, _)| k == key) {
                            return None;
                        }
                        tag.tfields.push((key.to_string(), subtags[from..i].join("-")));
                    }
                    if i == start {
                        return None;
                    }
                }
                'x' => {
                    if i == n {
                        return None;
                    }
                    tag.private = Some(subtags[i..].join("-"));
                    i = n;
                }
                _ => {
                    while i < n && subtags[i].len() >= 2 {
                        i += 1;
                    }
                    if i == start {
                        return None;
                    }
                    tag.other.push((c, subtags[start..i].join("-")));
                }
            }
        }
        Some(tag)
    }

    /// The language, script, region, and variants: `unicode_language_id`.
    pub fn base_name(&self) -> String {
        let mut out = self.language.clone();
        for part in self.script.iter().chain(self.region.iter()).chain(self.variants.iter()) {
            out.push('-');
            out.push_str(part);
        }
        out
    }

    /// The `-u-` extension with its first hyphen, or an empty string.
    pub fn unicode_extension(&self) -> String {
        if self.attributes.is_empty() && self.keywords.is_empty() {
            return String::new();
        }
        let mut out = String::from("-u");
        for a in &self.attributes {
            out.push('-');
            out.push_str(a);
        }
        for (k, v) in &self.keywords {
            out.push('-');
            out.push_str(k);
            if !v.is_empty() {
                out.push('-');
                out.push_str(v);
            }
        }
        out
    }

    /// The full identifier. The extensions are in the order of their singletons. The private use part is last.
    pub fn to_text(&self) -> String {
        let mut exts: Vec<(char, String)> = self.other.clone();
        if self.tlang.is_some() || !self.tfields.is_empty() {
            let mut t = String::new();
            if let Some(lang) = &self.tlang {
                t.push_str(&lang.base_name().to_ascii_lowercase());
            }
            for (k, v) in &self.tfields {
                if !t.is_empty() {
                    t.push('-');
                }
                t.push_str(k);
                t.push('-');
                t.push_str(v);
            }
            exts.push(('t', t));
        }
        let u = self.unicode_extension();
        if !u.is_empty() {
            exts.push(('u', u[3..].to_string()));
        }
        exts.sort_by_key(|(c, _)| *c);
        let mut out = self.base_name();
        for (c, text) in exts {
            out.push('-');
            out.push(c);
            out.push('-');
            out.push_str(&text);
        }
        if let Some(p) = &self.private {
            out.push_str("-x-");
            out.push_str(p);
        }
        out
    }

    /// The value of a `-u-` keyword.
    pub fn keyword(&self, key: &str) -> Option<&str> {
        self.keywords.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// Set or replace a `-u-` keyword. The keywords stay in the order of their keys.
    pub fn set_keyword(&mut self, key: &str, value: &str) {
        match self.keywords.iter_mut().find(|(k, _)| k == key) {
            Some(entry) => entry.1 = value.to_string(),
            None => {
                self.keywords.push((key.to_string(), value.to_string()));
                self.keywords.sort_by(|a, b| a.0.cmp(&b.0));
            }
        }
    }

    /// A copy without the `-u-` extension.
    pub fn without_unicode(&self) -> Tag {
        let mut t = self.clone();
        t.attributes.clear();
        t.keywords.clear();
        t
    }

    /// Change the tag to its canonical form (UTS 35, Annex C). `likely` gives the likely subtags of a key
    /// such as `ru` or `und-Armn`: a region with more than one replacement needs them.
    pub fn canonicalize(&mut self, likely: &dyn Fn(&str) -> Option<String>) {
        self.canonicalize_langid(likely);
        self.attributes.sort();
        for (key, value) in self.keywords.iter_mut() {
            *value = canonical_u_value(key, value);
        }
        self.keywords.sort_by(|a, b| a.0.cmp(&b.0));
        if let Some(lang) = &mut self.tlang {
            lang.canonicalize_langid(likely);
        }
        for (key, value) in self.tfields.iter_mut() {
            if let Some(v) = find(TRANSFORM_TYPE_ALIASES, &format!("{key} {value}")) {
                *value = v.to_string();
            }
        }
        self.tfields.sort_by(|a, b| a.0.cmp(&b.0));
        self.other.sort_by_key(|(c, _)| *c);
    }

    fn canonicalize_langid(&mut self, likely: &dyn Fn(&str) -> Option<String>) {
        self.variants.sort();
        // The language rules. A rule can set the script and the region, thus the loop runs until no rule applies.
        for _ in 0..8 {
            if !(self.apply_complex_alias() || self.apply_language_alias()) {
                break;
            }
        }
        if let Some(s) = self.script.as_deref().and_then(|s| find(SCRIPT_ALIASES, s)) {
            self.script = Some(s.to_string());
        }
        if let Some(replacement) = self.region.as_deref().and_then(|r| find(REGION_ALIASES, r)) {
            let mut choice = replacement.split(' ').next().unwrap_or(replacement);
            if replacement.contains(' ') {
                // Use the likely region of the language and the script when the list has it.
                let mut keys = Vec::new();
                if let Some(s) = &self.script {
                    keys.push(format!("{}-{s}", self.language));
                }
                keys.push(self.language.clone());
                let region = keys.iter().find_map(|k| likely(k)).and_then(|t| Tag::parse(&t)).and_then(|t| t.region);
                if let Some(r) = region.as_deref().and_then(|r| replacement.split(' ').find(|x| *x == r)) {
                    choice = r;
                }
            }
            self.region = Some(choice.to_string());
        }
        for v in self.variants.iter_mut() {
            if let Some(r) = find(VARIANT_ALIASES, v) {
                *v = r.to_string();
            }
        }
        self.variants.sort();
        self.variants.dedup();
    }

    /// Use the first rule with more than one subtag that matches. The result says if a rule matched.
    fn apply_complex_alias(&mut self) -> bool {
        for (source, replacement) in COMPLEX_LANGUAGE_ALIASES {
            let parts: Vec<&str> = source.split('-').collect();
            // A source that is not a language identifier (for example `i-klingon`) cannot match a valid tag.
            let lower: Vec<String> = parts.iter().map(|p| p.to_ascii_lowercase()).collect();
            let refs: Vec<&str> = lower.iter().map(|s| s.as_str()).collect();
            let Some((rule, used)) = parse_langid(&refs, 0) else { continue };
            if used != refs.len() {
                continue;
            }
            if rule.language != "und" && rule.language != self.language {
                continue;
            }
            if rule.script.is_some() && rule.script != self.script {
                continue;
            }
            if rule.region.is_some() && rule.region != self.region {
                continue;
            }
            if !rule.variants.iter().all(|v| self.variants.contains(v)) {
                continue;
            }
            let Some(target) = Tag::parse(replacement) else { continue };
            if target.private.is_some() {
                continue;
            }
            if rule.script.is_some() {
                self.script = None;
            }
            if rule.region.is_some() {
                self.region = None;
            }
            self.variants.retain(|v| !rule.variants.contains(v));
            self.merge_replacement(&target);
            return true;
        }
        false
    }

    fn apply_language_alias(&mut self) -> bool {
        let Some(replacement) = find(LANGUAGE_ALIASES, &self.language) else { return false };
        let Some(target) = Tag::parse(replacement) else { return false };
        self.merge_replacement(&target);
        true
    }

    /// Take the language of the replacement. Take its script, region, and variants where the tag has none.
    fn merge_replacement(&mut self, target: &Tag) {
        if target.language != "und" {
            self.language = target.language.clone();
        }
        if self.script.is_none() {
            self.script = target.script.clone();
        }
        if self.region.is_none() {
            self.region = target.region.clone();
        }
        for v in &target.variants {
            if !self.variants.contains(v) {
                self.variants.push(v.clone());
            }
        }
        self.variants.sort();
    }

    /// Add the likely subtags (UTS 35, section 4.3). `None` means that the data has no entry for the tag.
    pub fn maximize(&self, likely: &dyn Fn(&str) -> Option<String>) -> Option<Tag> {
        let lang = self.language.as_str();
        let script = self.script.as_deref().filter(|s| *s != "Zzzz");
        let region = self.region.as_deref().filter(|r| *r != "ZZ");
        let mut keys = Vec::new();
        if let (Some(s), Some(r)) = (script, region) {
            keys.push(format!("{lang}-{s}-{r}"));
        }
        if let Some(s) = script {
            keys.push(format!("{lang}-{s}"));
        }
        if let Some(r) = region {
            keys.push(format!("{lang}-{r}"));
        }
        keys.push(lang.to_string());
        if let Some(s) = script {
            keys.push(format!("und-{s}"));
        }
        if let Some(r) = region {
            keys.push(format!("und-{r}"));
        }
        if lang != "und" && script.is_none() && region.is_none() {
            // An unknown language keeps its subtag and gets no other subtags.
        } else {
            keys.push("und".to_string());
        }
        let found = keys.iter().find_map(|k| likely(k)).and_then(|t| Tag::parse(&t))?;
        let mut out = self.clone();
        if lang == "und" {
            out.language = found.language;
        }
        out.script = script.map(str::to_string).or(found.script);
        out.region = region.map(str::to_string).or(found.region);
        Some(out)
    }

    /// Remove the subtags that `maximize` adds again (UTS 35, section 4.3).
    pub fn minimize(&self, likely: &dyn Fn(&str) -> Option<String>) -> Option<Tag> {
        let max = self.maximize(likely)?;
        let base = |script: bool, region: bool| {
            let mut t = max.clone();
            if !script {
                t.script = None;
            }
            if !region {
                t.region = None;
            }
            t
        };
        for (script, region) in [(false, false), (false, true), (true, false)] {
            let trial = base(script, region);
            if trial.maximize(likely).is_some_and(|m| m.base_name() == max.base_name()) {
                return Some(trial);
            }
        }
        Some(max)
    }
}

/// Binary search in a table of pairs.
fn find(table: &'static [(&'static str, &'static str)], key: &str) -> Option<&'static str> {
    table.binary_search_by(|(k, _)| (*k).cmp(key)).ok().map(|i| table[i].1)
}

/// The canonical value of a `-u-` keyword: lower case, the preferred type, and no `true`.
pub fn canonical_u_value(key: &str, value: &str) -> String {
    let mut value = value.to_ascii_lowercase();
    if let Some(v) = find(UNICODE_TYPE_ALIASES, &format!("{key} {value}")) {
        value = v.to_string();
    }
    if key == "sd" || key == "rg" {
        if let Some(v) = find(SUBDIVISION_ALIASES, &value) {
            let v = v.split(' ').next().unwrap_or(v);
            // A replacement that is a region becomes the "all of the region" subdivision.
            value = if v.len() == 2 { format!("{}zzzz", v.to_ascii_lowercase()) } else { v.to_ascii_lowercase() };
        }
    }
    if value == "true" {
        value.clear();
    }
    value
}

/// Parse and canonicalize. `None` means that the text is not structurally valid.
pub fn canonicalize(text: &str, likely: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let mut tag = Tag::parse(text)?;
    tag.canonicalize(likely);
    Some(tag.to_text())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn likely(key: &str) -> Option<String> {
        let table = [("ru", "ru-Cyrl-RU"), ("und-Armn", "hy-Armn-AM"), ("en", "en-Latn-US"), ("zh-TW", "zh-Hant-TW"), ("zh", "zh-Hans-CN"), ("und", "en-Latn-US")];
        table.iter().find(|(k, _)| *k == key).map(|(_, v)| v.to_string())
    }

    fn canon(text: &str) -> Option<String> {
        canonicalize(text, &likely)
    }

    #[test]
    fn structure() {
        for bad in ["", "e", "en-", "en--US", "root", "en_US", "abcd", "en-u", "en-t", "en-x", "en-a", "en-fonipa-fonipa", "en-u-ca-gregory-u-nu-latn", "i-klingon", "zh-min-nan", "en-t-d0"] {
            assert_eq!(Tag::parse(bad), None, "{bad}");
        }
        for good in ["en", "EN-us", "zh-hant-tw", "de-1996", "en-u-attr-ca-gregory", "en-t-ja-h0-hybrid", "und-x-a", "en-a-bb-x-cc"] {
            assert!(Tag::parse(good).is_some(), "{good}");
        }
    }

    #[test]
    fn canonical_form() {
        assert_eq!(canon("EN-us").as_deref(), Some("en-US"));
        assert_eq!(canon("zh-HANT-tw-u-NU-hanidec-CA-chinese").as_deref(), Some("zh-Hant-TW-u-ca-chinese-nu-hanidec"));
        assert_eq!(canon("en-u-kn-true").as_deref(), Some("en-u-kn"));
        assert_eq!(canon("en-u-ca-islamicc").as_deref(), Some("en-u-ca-islamic-civil"));
        assert_eq!(canon("cmn-hans-cn").as_deref(), Some("zh-Hans-CN"));
        assert_eq!(canon("sgn-GR").as_deref(), Some("gss"));
        assert_eq!(canon("ja-Latn-hepburn-heploc").as_deref(), Some("ja-Latn-alalc97"));
        assert_eq!(canon("ru-SU").as_deref(), Some("ru-RU"));
        assert_eq!(canon("und-Armn-SU").as_deref(), Some("und-Armn-AM"));
        assert_eq!(canon("und-Qaai").as_deref(), Some("und-Zinh"));
        assert_eq!(canon("en-b-bb-a-aa-x-zz").as_deref(), Some("en-a-aa-b-bb-x-zz"));
        assert_eq!(canon("und-t-EN-us-m0-names").as_deref(), Some("und-t-en-us-m0-prprname"));
        assert_eq!(canon("sh").as_deref(), Some("sr-Latn"));
    }

    #[test]
    fn likely_subtags() {
        let t = Tag::parse("zh-TW").unwrap();
        assert_eq!(t.maximize(&likely).unwrap().to_text(), "zh-Hant-TW");
        let t = Tag::parse("en-Latn-US").unwrap();
        assert_eq!(t.minimize(&likely).unwrap().to_text(), "en");
        assert_eq!(Tag::parse("und").unwrap().maximize(&likely).unwrap().to_text(), "en-Latn-US");
    }
}
