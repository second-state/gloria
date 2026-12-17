//! The native functions of `globals.js`: the report of a script error, `CSS.supports`, random bytes for `crypto`,
//! and the switch of the observers of the layout.

use super::{arg, core, string, R};
use crate::css::feature_values::FeatureValuesRule;
use crate::dom::DomTree;
use crate::page::LogLevel;
use gloria_js::{ObjId, Value, Vm};

/// `$.scriptError(message, url, line, column, stack)`: an error of a script that no code of the page handled.
/// The console log gets the message with the position, and the host gets `PageEvent::ScriptError`.
/// A line of 0 means that the position is not known.
fn script_error(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let message = string(vm, arg(args, 0))?;
    let file = string(vm, arg(args, 1))?;
    let line = number(arg(args, 2));
    let column = number(arg(args, 3));
    let stack = if arg(args, 4).is_string() { Some(string(vm, arg(args, 4))?) } else { None };
    if let Some(c) = core(vm) {
        if line > 0 {
            c.script_error(message, Some(gloria_js::SourcePos { file, line, column }), stack);
        } else {
            if c.worker_id == 0 {
                c.log(LogLevel::Error, if file.is_empty() { message.clone() } else { format!("{message} ({file})") });
            }
            c.push_script_error(crate::page::ScriptErrorInfo { message, url: file, line: None, column: None, stack });
        }
    }
    Ok(Value::UNDEFINED)
}

/// A line or a column that a script gave: a number, or 0.
fn number(v: Value) -> u32 {
    v.as_int().map(|i| i as f64).or(v.as_num()).unwrap_or(0.0) as u32
}

/// `$.errorSite(value)`: where the engine made or threw a value that no code caught. The result is `null`, or
/// the array `[url, line, column, stack]`. `stack` is `undefined` for a value that is not an Error object.
fn error_site(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let v = arg(args, 0);
    let stack = vm.error_stack(v);
    let Some(pos) = vm.error_pos(v) else { return Ok(Value::NULL) };
    let file = vm.str(&pos.file);
    let stack = stack.map_or(Value::UNDEFINED, |s| vm.str(&s));
    Ok(Value::obj(vm.new_array(vec![file, Value::num(pos.line as f64), Value::num(pos.column as f64), stack])))
}

/// `$.stackNow()`: the lines of the active calls of scripts, for `console.trace`.
fn stack_now(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    let text: String = vm.current_stack().lines().filter(|l| !l.is_empty() && !l.ends_with("<anonymous>") && !l.ends_with("<anonymous>)")).map(|l| format!("\n{l}")).collect();
    Ok(vm.str(&text))
}

/// `$.compileAt(text, element)`: compile the text of an event handler attribute as a script of the document
/// that starts at the line of the element. The errors of the handler then have the line of the element.
fn compile_at(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let text = string(vm, arg(args, 0))?;
    let line = crate::dom::NodeId::from_value(vm, arg(args, 1)).map_or(0, |n| vm.source_line(n));
    let url = core(vm).map(|c| c.url.clone()).unwrap_or_default();
    vm.eval_script_at(&text, &url, line.saturating_sub(1), 0)
}

/// `$.functionBody(Function, parameters, text)`: throws a SyntaxError if the text is not the body of a function.
/// The text is an event handler attribute that the policies permitted (`events::handler`), so the constructor
/// runs without the hook of the policies. It gets two strings: no script runs in the call.
fn function_body(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    vm.set_compile_strings_hook(|_, _| Ok(()));
    let made = vm.construct(arg(args, 0), &[arg(args, 1), arg(args, 2)], arg(args, 0));
    vm.set_compile_strings_hook(crate::policy::compile_strings);
    made.map(|_| Value::UNDEFINED)
}

/// `$.sourceLine(element)`: the line of the start tag of the element in the text of the document, or 0.
fn source_line(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let line = crate::dom::NodeId::from_value(vm, arg(args, 0)).map_or(0, |n| vm.source_line(n));
    Ok(Value::num(line as f64))
}

/// `$.cssSupports(condition)` and `$.cssSupports(property, value)`: `CSS.supports`.
fn css_supports(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let first = css_arg(vm, args)?;
    let ok = if args.len() >= 2 {
        let value = string(vm, arg(args, 1))?;
        super::count_css(vm, value.len())?;
        crate::css::sheet::supports_declaration(&first, &value)
    } else {
        // The text is a condition of `@supports`, or one declaration without its parentheses.
        use crate::host::TextHost;
        let fonts = core(vm).map_or(crate::host::FontFormats::NONE, |c| crate::font::page_formats(c.hosts.text.get_mut().font_formats()));
        crate::css::sheet::page_supports(&first, fonts) || crate::css::sheet::page_supports(&format!("({first})"), fonts)
    };
    Ok(Value::bool(ok))
}

/// The place of the number that the bindings give (`rulePlaces` in `globals.js`).
fn place(v: Value) -> crate::css::rule_text::Place {
    use crate::css::rule_text::Place;
    match v.as_int() {
        Some(1) => Place::Style,
        Some(2) => Place::Scope,
        Some(3) => Place::Keyframes,
        Some(4) => Place::Page,
        Some(5) => Place::Function,
        _ => Place::Sheet,
    }
}

/// The text of the first argument. Its bytes are steps: a parser reads them.
fn css_arg(vm: &mut Vm, args: &[Value]) -> Result<String, Value> {
    let text = string(vm, arg(args, 0))?;
    super::count_css(vm, text.len())?;
    Ok(text)
}

fn text_or_null(vm: &mut Vm, text: Option<&str>) -> Value {
    text.map_or(Value::NULL, |t| vm.str(t))
}

/// The entry of a rule for `makeRule`: `[kind, text, open, parts]`.
fn rule_entry(vm: &mut Vm, rule: &crate::css::rule_text::RuleText) -> Value {
    let parts = rule.parts.iter().map(|p| text_or_null(vm, p.as_deref())).collect();
    let parts = Value::obj(vm.new_array(parts));
    let values = vec![vm.str(rule.kind), vm.str(&rule.text), Value::num(rule.open as f64), parts];
    Value::obj(vm.new_array(values))
}

fn quirk(vm: &mut Vm) -> bool {
    core(vm).is_some_and(|c| c.has_quirks())
}

/// `$.ruleList(text, place)`: the entries of the rules of a text that are valid at a place.
fn rule_list(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let text = css_arg(vm, args)?;
    let quirk = quirk(vm);
    let rules = crate::css::rule_text::rules(&text, place(arg(args, 1)), quirk);
    drop(text);
    vm.tick(rules.len() as u64)?;
    let entries = rules.iter().map(|rule| rule_entry(vm, rule)).collect();
    Ok(Value::obj(vm.new_array(entries)))
}

/// `$.ruleOne(text, place)`: the entry of the one rule of a text, or the name of the exception.
fn rule_one(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    use crate::css::rule_text::{one_rule, Refused};
    let text = css_arg(vm, args)?;
    let quirk = quirk(vm);
    Ok(match one_rule(&text, place(arg(args, 1)), quirk) {
        Ok(rule) => rule_entry(vm, &rule),
        Err(Refused::Syntax) => vm.str("SyntaxError"),
        Err(Refused::Hierarchy) => vm.str("HierarchyRequestError"),
    })
}

/// `$.ruleSelector(text, place)`: the normal form of the selectors of a style rule at a place, or `null`.
fn rule_selector(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let text = css_arg(vm, args)?;
    let text = crate::css::rule_text::selectors(&text, place(arg(args, 1)));
    Ok(text_or_null(vm, text.as_deref()))
}

/// `$.keyText(text)`: the normal form of the selector of a keyframe, or `null`.
fn key_text(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let text = css_arg(vm, args)?;
    let text = crate::css::rule_text::key_text(&text);
    Ok(text_or_null(vm, text.as_deref()))
}

/// `$.pageText(text)`: the normal form of the selector of an `@page` rule, or `null`.
fn page_text(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let text = css_arg(vm, args)?;
    let text = crate::css::rule_text::page_text(&text);
    Ok(text_or_null(vm, text.as_deref()))
}

/// `$.mediaList(text)`: the normal forms of the queries of a media list.
fn media_list(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let text = css_arg(vm, args)?;
    let list = crate::css::rule_text::media_queries(&text);
    let values = list.iter().map(|t| vm.str(t)).collect();
    Ok(Value::obj(vm.new_array(values)))
}

/// `$.blockText(text, kind)`: the normal form of the declaration block of a rule.
fn block_text(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    use crate::css::declarations::{Block, BlockKind};
    let text = css_arg(vm, args)?;
    let block = Block::parse_as(&text, BlockKind::of_rule(&string(vm, arg(args, 1))?));
    Ok(vm.str(&block.text()))
}

/// `$.propertyRule(text)`: `[cssText, name, syntax, inherits, initialValue]` of an `@property` rule, or `null` if the
/// text is not such a rule. The initial value is `null` if the rule has none.
fn property_rule(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let text = css_arg(vm, args)?;
    let Some(r) = crate::css::sheet::parse_property_rule(&text) else { return Ok(Value::NULL) };
    let initial = r.initial.as_ref().map_or(Value::NULL, |text| vm.str(text));
    let values = vec![vm.str(&r.css_text()), vm.str(&r.name), vm.str(&r.syntax_text), Value::bool(r.inherits), initial];
    Ok(Value::obj(vm.new_array(values)))
}

/// `$.registerProperty(name, syntax, inherits, initialValue)`: registers a custom property in the document of the
/// caller. `initialValue` is `null` if the script gave none. The result is `null`, or the name of the exception.
fn register_property(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    use crate::css::registered::{Registration, MAX_PROPERTY_RULES};
    let name = string(vm, arg(args, 0))?;
    let syntax = string(vm, arg(args, 1))?;
    let initial = match arg(args, 3) {
        v if v.is_nullish() => None,
        v => Some(string(vm, v)?),
    };
    let bytes = name.len() + syntax.len() + initial.as_ref().map_or(0, String::len);
    super::count_css(vm, bytes)?;
    let foreign = super::worker::foreign(vm);
    let Some(c) = core(vm) else { return Ok(Value::NULL) };
    if c.registered.iter().any(|r| *r.name == *name) {
        return Ok(vm.str("InvalidModificationError"));
    }
    let Some(registration) = Registration::new(&name, &syntax, arg(args, 2) == Value::TRUE, initial.as_deref()) else {
        return Ok(vm.str("SyntaxError"));
    };
    let charge = crate::budget::Charge::take(&c.blob_held, 2 * bytes + std::mem::size_of::<Registration>(), foreign);
    let (Some(charge), true) = (charge, c.registered.len() < MAX_PROPERTY_RULES) else {
        return vm.range_err("The document has too many registered properties");
    };
    c.registered.push(std::rc::Rc::new(registration));
    c.registered_charges.push(charge);
    c.style_dirty = true;
    Ok(Value::NULL)
}

/// `$.counterRule(text)`: the text of an `@counter-style` rule with its valid descriptors, or `null` if the text
/// is not such a rule.
fn counter_rule(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let text = css_arg(vm, args)?;
    match crate::css::sheet::parse_counter_style_rule(&text) {
        Some(rule) => Ok(vm.str(&rule.css_text())),
        None => Ok(Value::NULL),
    }
}

/// `$.counterRuleGet(text, key)`: the name of an `@counter-style` rule (the key `name`), or the text of one of
/// its descriptors. The text is empty if the rule does not have the descriptor.
fn counter_rule_get(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let text = css_arg(vm, args)?;
    let key = string(vm, arg(args, 1))?;
    let out = match crate::css::sheet::parse_counter_style_rule(&text) {
        Some(rule) if key == "name" => rule.name.to_string(),
        Some(rule) => rule.descriptor_text(&key).to_string(),
        None => String::new(),
    };
    Ok(vm.str(&out))
}

/// `$.counterRuleSet(text, key, value)`: the text of an `@counter-style` rule with a new name or a new value of
/// a descriptor, or `null` if the value is not valid for the rule.
fn counter_rule_set(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let text = css_arg(vm, args)?;
    let key = string(vm, arg(args, 1))?;
    let value = string(vm, arg(args, 2))?;
    super::count_css(vm, value.len())?;
    let next = crate::css::sheet::parse_counter_style_rule(&text).and_then(|rule| match key.as_str() {
        "name" => rule.with_name(&value),
        _ => rule.with_descriptor(&key, &value),
    });
    match next {
        Some(rule) => Ok(vm.str(&rule.css_text())),
        None => Ok(Value::NULL),
    }
}

/// `$.featureRule(text)`: the normal form of an `@font-feature-values` rule, or `null` if the text is not such a rule.
fn feature_rule(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let text = css_arg(vm, args)?;
    let text = FeatureValuesRule::from_text(&text).map(|rule| rule.css_text());
    Ok(text_or_null(vm, text.as_deref()))
}

/// `$.featureFamilies(text, families)`: the families of the rule, or the text of the rule with other families.
fn feature_families(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let text = css_arg(vm, args)?;
    let Some(rule) = FeatureValuesRule::from_text(&text) else { return Ok(Value::NULL) };
    if args.len() < 2 {
        return Ok(vm.str(&rule.families_text()));
    }
    let families = string(vm, arg(args, 1))?;
    super::count_css(vm, families.len())?;
    Ok(vm.str(&rule.with_families(&families).css_text()))
}

/// `$.featureValues(text, block)`: an array with the name and the array of the values for each entry of a block.
fn feature_values(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let text = css_arg(vm, args)?;
    let block = string(vm, arg(args, 1))?;
    let Some(rule) = FeatureValuesRule::from_text(&text) else { return Ok(Value::NULL) };
    let mut entries = Vec::new();
    for (name, values) in rule.names(&block) {
        let name = vm.str(name);
        let values = vm.new_array(values.iter().map(|v| Value::num(f64::from(*v))).collect());
        entries.push(Value::obj(vm.new_array(vec![name, Value::obj(values)])));
    }
    Ok(Value::obj(vm.new_array(entries)))
}

/// `$.featureValuesSet(text, block, name, ...values)`: the text of the rule with other values of a name. Without values, the
/// name goes away; without a name, the block is empty.
fn feature_values_set(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let text = css_arg(vm, args)?;
    let block = string(vm, arg(args, 1))?;
    let Some(mut rule) = FeatureValuesRule::from_text(&text) else { return Ok(Value::NULL) };
    if args.len() < 3 {
        rule.clear(&block);
    } else {
        let name = string(vm, args[2])?;
        let mut values = Vec::new();
        for v in &args[3..] {
            values.push(vm.to_number(*v)? as u32);
        }
        rule.set(&block, &name, &values);
    }
    Ok(vm.str(&rule.css_text()))
}

/// `$.randomBytes(count)`: an ArrayBuffer with bytes from the entropy of the host (`host::Entropy`).
fn random_bytes(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let count = (vm.to_number(arg(args, 0))? as usize).min(65536);
    let mut bytes = vec![0u8; count];
    match core(vm) {
        Some(c) => c.hosts.entropy.fill(&mut bytes),
        None => return vm.type_err("The page has no entropy now"),
    }
    vm.new_array_buffer(&bytes).map(Value::obj)
}

/// `$.btoa(value)`: the base64 text of a string that has one byte for each character, or `null` for a string
/// with a character above U+00FF. If `value` is an ArrayBuffer, the text has its bytes: the structured clone makes
/// the text of the bytes of a Blob without a string for the bytes.
fn btoa(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let bytes = match vm.array_buffer_bytes(arg(args, 0)) {
        Some(bytes) => bytes,
        None => {
            let text = string(vm, arg(args, 0))?;
            let mut bytes = Vec::with_capacity(text.len());
            for c in text.chars() {
                match u8::try_from(c as u32) {
                    Ok(b) => bytes.push(b),
                    Err(_) => return Ok(Value::NULL),
                }
            }
            bytes
        }
    };
    vm.check_str_len(bytes.len().div_ceil(3) * 4)?;
    Ok(vm.heap.str_from(&crate::net::http::base64_encode(&bytes)))
}

/// `$.atob(text, buffer)`: the string with one character for each byte of the base64 text (forgiving-base64 decode
/// of the Infra Standard), or `null` for text that is not base64. If `buffer` is true, the result is an ArrayBuffer
/// with the bytes: the structured clone reads the bytes of a text record without a string for each byte.
fn atob(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let text = string(vm, arg(args, 0))?;
    match crate::net::http::forgiving_base64_decode(&text) {
        Some(bytes) if arg(args, 1) == Value::TRUE => super::net::new_buffer(vm, &bytes),
        Some(bytes) => {
            let out: String = bytes.iter().map(|&b| b as char).collect();
            Ok(vm.heap.str_from(&out))
        }
        None => Ok(Value::NULL),
    }
}

/// `$.digest(algorithm, bytes)`: the digest of an ArrayBuffer, or `null` for an algorithm that is not known.
fn digest(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let name = string(vm, arg(args, 0))?;
    let Some(algorithm) = super::digest::Algorithm::from_name(&name) else { return Ok(Value::NULL) };
    let bytes = vm.array_buffer_bytes(arg(args, 1)).unwrap_or_default();
    // The work counts as steps of the task: a script cannot make the page calculate without end.
    vm.tick(super::crypto::hash_steps(algorithm, bytes.len()))?;
    vm.new_array_buffer(&super::digest::digest(algorithm, &bytes)).map(Value::obj)
}

/// `$.observing(on)`: true while a `ResizeObserver` or an `IntersectionObserver` has a target. The page then calls
/// the observers after each layout.
fn observing(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let on = vm.to_boolean(arg(args, 0));
    if let Some(c) = core(vm) {
        c.observing = on;
    }
    Ok(Value::UNDEFINED)
}

/// `$.image(what, el)`. `load`: a script set the `src` or the `srcset` of the image, so the page loads the source
/// that the element selects and sends `load` or `error` to the element.
/// `info`: `[complete, naturalWidth, naturalHeight, currentSrc]`. `rendered`: true if the element has a box in the
/// document that the page shows, after a layout.
fn image(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let what = string(vm, arg(args, 0))?;
    let el = super::this_el(vm, arg(args, 1))?;
    if what == "rendered" {
        super::with_core(vm, |vm, c| c.update_layout(vm));
        return Ok(Value::bool(vm.layout_rect(el).is_some()));
    }
    if what == "load" {
        // The page holds the element until its event. The GC must keep it in this task also.
        vm.document_data_mut().pinned.push(el);
    }
    if what == "load" {
        super::with_core(vm, |vm, c| c.script_image(vm, el));
        return Ok(Value::UNDEFINED);
    }
    let Some((complete, width, height, current)) = super::with_core(vm, |vm, c| c.image_facts(vm, el)) else { return Ok(Value::UNDEFINED) };
    let values = vec![Value::bool(complete), Value::num(width as f64), Value::num(height as f64), vm.str(&current)];
    Ok(Value::obj(vm.new_array(values)))
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let list: &[(&str, u32, gloria_js::NativeFn)] = &[("image", 2, image), ("featureRule", 1, feature_rule), ("featureFamilies", 2, feature_families), ("featureValues", 2, feature_values), ("featureValuesSet", 3, feature_values_set), ("scriptError", 5, script_error), ("errorSite", 1, error_site), ("stackNow", 0, stack_now), ("compileAt", 2, compile_at), ("functionBody", 3, function_body), ("sourceLine", 1, source_line), ("cssSupports", 2, css_supports), ("ruleList", 2, rule_list), ("ruleOne", 2, rule_one), ("ruleSelector", 2, rule_selector), ("keyText", 1, key_text), ("pageText", 1, page_text), ("mediaList", 1, media_list), ("blockText", 2, block_text), ("propertyRule", 1, property_rule), ("registerProperty", 4, register_property), ("counterRule", 1, counter_rule), ("counterRuleGet", 2, counter_rule_get), ("counterRuleSet", 3, counter_rule_set), ("randomBytes", 1, random_bytes), ("digest", 2, digest), ("btoa", 1, btoa), ("atob", 1, atob), ("observing", 1, observing)];
    for (name, length, f) in list {
        vm.method(internal, name, *length, *f);
    }
}
