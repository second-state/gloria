//! `Intl.Locale`. The internal slot is the canonical tag. Each getter reads the tag.

use super::data::LocaleInfo;
use super::tag::{self, Tag};
use super::*;

const PROTO: &str = "IntlLocalePrototype";

fn this_tag(vm: &mut Vm, this: Value, method: &str) -> JsResult<Tag> {
    match intl_data(vm, this) {
        Some(IntlData::Locale(t)) => Ok((**t).clone()),
        _ => vm.type_err(&format!("Intl.Locale.prototype.{method} called on an object that is not an Intl.Locale")),
    }
}

fn new_locale(vm: &mut Vm, t: Tag) -> Value {
    let p = vm.realm.intrinsics[PROTO];
    let kind = ObjectKind::Intl(Box::new(IntlObject { data: IntlData::Locale(Box::new(t)), values: Vec::new() }));
    Value::obj(vm.heap.alloc_object(Value::obj(p), kind))
}

/// The value of the `firstDayOfWeek` option as a `fw` value: a digit becomes the name of the day.
fn weekday_value(text: &str) -> String {
    match text {
        "0" | "7" => "sun",
        "1" => "mon",
        "2" => "tue",
        "3" => "wed",
        "4" => "thu",
        "5" => "fri",
        "6" => "sat",
        other => other,
    }
    .to_string()
}

fn locale_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    if nt.is_undefined() {
        return vm.type_err("Intl.Locale must be called with new");
    }
    let obj = create(vm, nt, PROTO, IntlData::Locale(Box::default()))?;
    let (t, options) = (arg(args, 0), arg(args, 1));
    if !t.is_string() && !t.is_object() {
        return vm.type_err("The first argument of Intl.Locale must be a string or an object");
    }
    let text = match locale_of(vm, t) {
        Some(text) => text,
        None => vm.to_rust_string(t)?,
    };
    let options = coerce_options(vm, options)?;
    // UpdateLanguageId.
    let Some(mut parsed) = Tag::parse(&text) else { return vm.range_err(&format!("Incorrect locale information provided: {text}")) };
    let language = string_option(vm, options, "language", &[])?;
    if language.as_deref().is_some_and(|l| !tag::is_language(l)) {
        return vm.range_err("The language option is not a language subtag");
    }
    let script = string_option(vm, options, "script", &[])?;
    if script.as_deref().is_some_and(|s| !tag::is_script(s)) {
        return vm.range_err("The script option is not a script subtag");
    }
    let region = string_option(vm, options, "region", &[])?;
    if region.as_deref().is_some_and(|r| !tag::is_region(r)) {
        return vm.range_err("The region option is not a region subtag");
    }
    let variants = string_option(vm, options, "variants", &[])?;
    let mut variant_list = None;
    if let Some(text) = &variants {
        let list: Vec<String> = text.split('-').map(|v| v.to_ascii_lowercase()).collect();
        let valid = list.iter().all(|v| tag::is_variant(v)) && list.iter().enumerate().all(|(i, v)| !list[..i].contains(v));
        if !valid {
            return vm.range_err("The variants option is not a list of variant subtags");
        }
        variant_list = Some(list);
    }
    parsed.canonicalize(&likely(vm));
    if let Some(l) = language {
        parsed.language = l.to_ascii_lowercase();
    }
    if let Some(s) = script {
        let mut s = s.to_ascii_lowercase();
        s[..1].make_ascii_uppercase();
        parsed.script = Some(s);
    }
    if let Some(r) = region {
        parsed.region = Some(r.to_ascii_uppercase());
    }
    if let Some(list) = variant_list {
        parsed.variants = list;
    }
    parsed.canonicalize(&likely(vm));

    // The keywords.
    let mut set = Vec::new();
    for (name, key) in [("calendar", "ca"), ("collation", "co")] {
        let v = string_option(vm, options, name, &[])?;
        if v.as_deref().is_some_and(|v| !tag::is_type(v)) {
            return vm.range_err(&format!("The {name} option is not a valid type"));
        }
        set.push((key, v));
    }
    let fw = string_option(vm, options, "firstDayOfWeek", &[])?.map(|v| weekday_value(&v));
    if fw.as_deref().is_some_and(|v| !tag::is_type(v)) {
        return vm.range_err("The firstDayOfWeek option is not a valid type");
    }
    set.push(("fw", fw));
    set.push(("hc", string_option(vm, options, "hourCycle", &["h11", "h12", "h23", "h24"])?));
    set.push(("kf", string_option(vm, options, "caseFirst", &["upper", "lower", "false"])?));
    set.push(("kn", bool_option(vm, options, "numeric")?.map(|b| b.to_string())));
    let nu = string_option(vm, options, "numberingSystem", &[])?;
    if nu.as_deref().is_some_and(|v| !tag::is_type(v)) {
        return vm.range_err("The numberingSystem option is not a valid type");
    }
    set.push(("nu", nu));
    for (key, value) in set {
        if let Some(v) = value {
            parsed.set_keyword(key, &tag::canonical_u_value(key, &v));
        }
    }
    if let Some(o) = intl_object_mut(vm, obj) {
        o.data = IntlData::Locale(Box::new(parsed));
    }
    Ok(obj)
}

fn maximize(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let t = this_tag(vm, this, "maximize")?;
    let max = t.maximize(&likely(vm)).unwrap_or(t);
    Ok(new_locale(vm, max))
}

fn minimize(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let t = this_tag(vm, this, "minimize")?;
    let min = t.minimize(&likely(vm)).unwrap_or(t);
    Ok(new_locale(vm, min))
}

fn to_string(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let t = this_tag(vm, this, "toString")?;
    Ok(vm.str(&t.to_text()))
}

/// The getters, by index: baseName, calendar, caseFirst, collation, firstDayOfWeek, hourCycle, language,
/// numberingSystem, numeric, region, script, variants.
const GETTERS: [&str; 12] = ["baseName", "calendar", "caseFirst", "collation", "firstDayOfWeek", "hourCycle", "language", "numberingSystem", "numeric", "region", "script", "variants"];

fn getter<const I: usize>(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let t = this_tag(vm, this, GETTERS[I])?;
    let text = |vm: &mut Vm, v: Option<String>| match v {
        Some(s) => vm.str(&s),
        None => Value::UNDEFINED,
    };
    let keyword = |key: &str| t.keyword(key).map(str::to_string);
    Ok(match I {
        0 => vm.str(&t.base_name()),
        1 => text(vm, keyword("ca")),
        2 => text(vm, keyword("kf")),
        3 => text(vm, keyword("co")),
        4 => text(vm, keyword("fw")),
        5 => text(vm, keyword("hc")),
        6 => vm.str(&t.language),
        7 => text(vm, keyword("nu")),
        8 => Value::bool(t.keyword("kn") == Some("")),
        9 => text(vm, t.region.clone()),
        10 => text(vm, t.script.clone()),
        _ => text(vm, (!t.variants.is_empty()).then(|| t.variants.join("-"))),
    })
}

/// The locale preferences of the tag from the host (RegionPreference). The region comes from the `rg` keyword,
/// then from the tag, then from the `sd` keyword. If there is none, the host uses the likely subtags.
fn info(vm: &mut Vm, t: &Tag) -> LocaleInfo {
    let mut base = Tag { language: t.language.clone(), script: t.script.clone(), region: t.region.clone(), ..Tag::default() };
    let region_of = |v: Option<&str>| v.filter(|v| v.len() >= 3 && v.is_char_boundary(2) && tag::is_region(&v[..2])).map(|v| v[..2].to_ascii_uppercase());
    if let Some(r) = region_of(t.keyword("rg").filter(|v| v.ends_with("zzzz"))) {
        base.region = Some(r);
    } else if base.region.is_none() {
        base.region = region_of(t.keyword("sd"));
    }
    host(vm).locale_info(&base.to_text()).unwrap_or_else(LocaleInfo::root)
}

/// getCalendars, getCollations, getHourCycles, getNumberingSystems: the keyword of the tag, or the list of the locale.
fn get_list<const I: usize>(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (name, key) = [("getCalendars", "ca"), ("getCollations", "co"), ("getHourCycles", "hc"), ("getNumberingSystems", "nu")][I];
    let t = this_tag(vm, this, name)?;
    if let Some(v) = t.keyword(key) {
        return Ok(string_array(vm, &[v.to_string()]));
    }
    let i = info(vm, &t);
    let mut list = [i.calendars, i.collations, i.hour_cycles, i.numbering_systems][I].clone();
    if I == 1 {
        list.sort();
    }
    Ok(string_array(vm, &list))
}

fn get_time_zones(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let t = this_tag(vm, this, "getTimeZones")?;
    if t.region.is_none() {
        return Ok(Value::UNDEFINED);
    }
    let mut list = info(vm, &t).time_zones;
    list.sort();
    Ok(string_array(vm, &list))
}

fn get_text_info(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let t = this_tag(vm, this, "getTextInfo")?;
    let rtl = info(vm, &t).right_to_left;
    let o = vm.new_object();
    match rtl {
        Some(rtl) => set_str(vm, o, "direction", if rtl { "rtl" } else { "ltr" }),
        None => set_prop(vm, o, "direction", Value::UNDEFINED),
    }
    Ok(Value::obj(o))
}

fn get_week_info(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let t = this_tag(vm, this, "getWeekInfo")?;
    let i = info(vm, &t);
    let days = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
    let first = t.keyword("fw").and_then(|fw| days.iter().position(|d| *d == fw)).map_or(i.first_day, |p| p as u8 + 1);
    let o = vm.new_object();
    set_prop(vm, o, "firstDay", Value::int(first as i32));
    let weekend: Vec<Value> = i.weekend.iter().map(|d| Value::int(*d as i32)).collect();
    let weekend = Value::obj(vm.new_array(weekend));
    set_prop(vm, o, "weekend", weekend);
    Ok(Value::obj(o))
}

pub fn install(vm: &mut Vm, intl: ObjId) {
    let (_, proto) = class(vm, intl, "Locale", 1, locale_ctor, PROTO);
    vm.method(proto, "maximize", 0, maximize);
    vm.method(proto, "minimize", 0, minimize);
    vm.method(proto, "toString", 0, to_string);
    let getters: [NativeFn; 12] = [
        getter::<0>, getter::<1>, getter::<2>, getter::<3>, getter::<4>, getter::<5>, getter::<6>, getter::<7>, getter::<8>, getter::<9>, getter::<10>,
        getter::<11>,
    ];
    for (name, f) in GETTERS.iter().zip(getters) {
        vm.getter(proto, name, f);
    }
    let lists: [(&str, NativeFn); 4] = [("getCalendars", get_list::<0>), ("getCollations", get_list::<1>), ("getHourCycles", get_list::<2>), ("getNumberingSystems", get_list::<3>)];
    for (name, f) in lists {
        vm.method(proto, name, 0, f);
    }
    vm.method(proto, "getTimeZones", 0, get_time_zones);
    vm.method(proto, "getTextInfo", 0, get_text_info);
    vm.method(proto, "getWeekInfo", 0, get_week_info);
}
