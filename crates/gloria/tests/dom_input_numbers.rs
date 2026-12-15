//! The numbers of an `input` element (HTML Standard, section 4.10.5): `pattern`, `min`, `max`, and `step` in the
//! constraint validation, `stepUp()` and `stepDown()`, `valueAsNumber`, `valueAsDate`, `list`, and the
//! pseudo-classes `:valid`, `:invalid`, `:in-range`, and `:out-of-range`.

mod common;

use common::{harness, Harness};

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// `flags(el)`: the names of the flags of the validity state that are true.
const FLAGS: &str = "const $ = (id) => document.getElementById(id);
    const NAMES = ['valueMissing', 'typeMismatch', 'patternMismatch', 'tooLong', 'tooShort', 'rangeUnderflow', 'rangeOverflow', 'stepMismatch', 'badInput', 'customError'];
    const flags = (el) => NAMES.filter((k) => el.validity[k]).join(',') || (el.validity.valid ? 'valid' : '?');";

#[test]
fn the_pattern_must_match_the_whole_value() {
    let mut h = harness(
        "<body><input id=a pattern='[0-9]{3}' value=1234><input id=b pattern='[0-9]{3}' value=123><input id=c pattern='a|b' value=ab>
         <input id=d pattern='[' value=x><input id=e pattern='x' value=''><input id=f type=number pattern='9' value=1>
         <input id=g type=email multiple pattern='.+@a\\.test' value='x@a.test,y@b.test'><input id=h pattern='\\p{Lu}[\\p{L}--[a-f]]' value='Az'>",
    );
    let out = eval(&mut h, &format!("{FLAGS} return ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h'].map((id) => flags($(id)));"));
    assert_eq!(out, r#"["patternMismatch","valid","patternMismatch","valid","valid","valid","patternMismatch","valid"]"#);
}

#[test]
fn a_script_cannot_change_the_result_of_the_pattern() {
    let mut h = harness("<body><input id=a pattern='[0-9]+' value=abc>");
    let out = eval(
        &mut h,
        &format!(
            "{FLAGS}
             RegExp.prototype.exec = () => ['abc'];
             RegExp.prototype.test = () => true;
             Object.defineProperty(RegExp.prototype, Symbol.match, {{ value: () => ['abc'] }});
             window.RegExp = function () {{ return {{ test: () => true, exec: () => [] }}; }};
             return [flags($('a')), $('a').checkValidity(), $('a').matches(':invalid')];"
        ),
    );
    assert_eq!(out, r#"["patternMismatch",false,true]"#);
}

#[test]
fn min_and_max_limit_each_type_with_a_number() {
    let mut h = harness(
        "<body><input id=n type=number min=2 max=4 value=5><input id=d type=date min=2024-02-01 max=2024-02-29 value=2024-01-31>
         <input id=m type=month max=2024-02 value=2024-03><input id=w type=week min=2024-W10 value=2024-W09>
         <input id=t type=time min=09:00 max=17:00 value=17:01><input id=l type=datetime-local min=2024-02-01T10:00 value=2024-02-01T09:59>
         <input id=r type=time min=22:00 max=02:00 value=12:00><input id=s type=time min=22:00 max=02:00 value=23:00>
         <input id=x type=text min=5 value=1>",
    );
    let out = eval(&mut h, &format!("{FLAGS} return ['n', 'd', 'm', 'w', 't', 'l', 'r', 's', 'x'].map((id) => flags($(id)));"));
    assert_eq!(
        out,
        r#"["rangeOverflow","rangeUnderflow","rangeOverflow","rangeUnderflow","rangeOverflow","rangeUnderflow","rangeUnderflow,rangeOverflow","valid","valid"]"#
    );
}

#[test]
fn the_step_starts_at_the_minimum() {
    let mut h = harness(
        "<body><input id=a type=number step=3 min=1><input id=b type=number step=3 min=1>
         <input id=c type=number><input id=d type=number step=any><input id=e type=number step=0.1>
         <input id=f type=date step=7 min=2024-01-01><input id=g type=date step=7 min=2024-01-01>
         <input id=h type=time><input id=i type=time step=1><input id=j type=month step=3>
         <input id=k type=week step=2><input id=l type=week step=2>
         <input id=m type=datetime-local step=900><input id=n type=number step=2 value=5>
         <input id=o type=number step=-1><input id=p type=number step=2 min=x>",
    );
    let out = eval(
        &mut h,
        &format!(
            "{FLAGS}
             const values = {{ a: '5', b: '7', c: '1.5', d: '1.5', e: '0.3', f: '2024-01-09', g: '2024-01-08', h: '10:00:30', i: '10:00:30', j: '1970-05',
               k: '1970-W03', l: '1970-W02', m: '2024-02-01T10:20', o: '0.5', p: '3' }};
             for (const id in values) $(id).value = values[id];
             return ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'j', 'k', 'l', 'm', 'n', 'o', 'p'].map((id) => flags($(id)) === 'stepMismatch' ? 1 : flags($(id)) === 'valid' ? 0 : flags($(id)));"
        ),
    );
    // The value attribute is the step base of `n`, so 5 is on a step.
    assert_eq!(out, "[1,0,1,0,0,1,0,1,0,1,0,1,1,0,1,1]");
}

#[test]
fn step_up_and_step_down_change_the_value() {
    let mut h = harness(
        "<body><input id=a type=number step=3 min=1 max=10 value=5><input id=b type=number><input id=c type=date value=2024-02-28>
         <input id=d type=time value=23:59><input id=e type=month value=2024-12><input id=f type=week value=2024-W52>
         <input id=g type=range value=50 step=10><input id=h type=datetime-local value=2024-02-29T23:59><input id=i type=text>
         <input id=j type=number step=any value=1><input id=k type=number min=5 max=1 value=3><input id=l type=number step=0.1 value=0.2>",
    );
    let out = eval(
        &mut h,
        "const $ = (id) => document.getElementById(id);
         const name = (f) => { try { f(); return 'none'; } catch (e) { return e.name; } };
         const out = [];
         // A value that is not on a step goes to the next step in the direction, and the count has no effect.
         $('a').stepUp(2); out.push($('a').value);
         $('a').stepUp(); out.push($('a').value);
         $('a').stepUp(5); out.push($('a').value);
         $('a').stepDown(2); out.push($('a').value);
         $('a').stepDown(9); out.push($('a').value);
         $('b').stepUp(); out.push($('b').value);
         $('b').stepDown(3); out.push($('b').value);
         $('c').stepUp(2); out.push($('c').value);
         $('d').stepUp(); out.push($('d').value);
         $('d').stepDown(); out.push($('d').value);
         $('e').stepUp(); out.push($('e').value);
         $('f').stepUp(); out.push($('f').value);
         $('g').stepDown(2); out.push($('g').value);
         $('h').stepUp(); out.push($('h').value);
         out.push(name(() => $('i').stepUp()), name(() => $('j').stepUp()));
         $('k').stepUp(); out.push($('k').value);
         $('l').stepUp(); out.push($('l').value);
         return out;",
    );
    assert_eq!(
        out,
        r#"["7","10","10","4","1","1","-2","2024-03-01","23:59","23:58","2025-01","2025-W01","30","2024-03-01T00:00","InvalidStateError","InvalidStateError","3","0.3"]"#
    );
}

#[test]
fn value_as_number_reads_and_writes_each_type() {
    let mut h = harness(
        "<body><input id=n type=number value=1.5><input id=d type=date value=1970-01-02><input id=m type=month value=1971-02>
         <input id=w type=week value=1970-W01><input id=t type=time value=00:01:02.5><input id=l type=datetime-local value=1970-01-01T00:01>
         <input id=r type=range value=7><input id=x type=text value=5><input id=e type=date value=nothing>",
    );
    let out = eval(
        &mut h,
        "const $ = (id) => document.getElementById(id);
         const name = (f) => { try { f(); return 'none'; } catch (e) { return e.name; } };
         const read = ['n', 'd', 'm', 'w', 't', 'l', 'r', 'x', 'e'].map((id) => String($(id).valueAsNumber));
         $('n').valueAsNumber = 0.25; $('d').valueAsNumber = 86400000 * 365; $('m').valueAsNumber = 25; $('w').valueAsNumber = 345600000;
         $('t').valueAsNumber = 3600000 + 1500; $('l').valueAsNumber = 86400000 + 61000; $('r').valueAsNumber = 300;
         const written = ['n', 'd', 'm', 'w', 't', 'l', 'r'].map((id) => $(id).value);
         $('d').valueAsNumber = NaN;
         return [read, written, $('d').value, name(() => { $('x').valueAsNumber = 1; }), name(() => { $('n').valueAsNumber = Infinity; })];",
    );
    assert_eq!(
        out,
        r#"[["1.5","86400000","13","-259200000","62500","60000","7","NaN","NaN"],["0.25","1971-01-01","1972-02","1970-W02","01:00:01.500","1970-01-02T00:01:01","100"],"","InvalidStateError","TypeError"]"#
    );
}

#[test]
fn value_as_date_reads_and_writes_a_date() {
    let mut h = harness(
        "<body><input id=d type=date value=2024-02-29><input id=m type=month value=2024-02><input id=w type=week value=2024-W09>
         <input id=t type=time value=13:45><input id=l type=datetime-local value=2024-02-29T13:45><input id=n type=number value=1>",
    );
    let out = eval(
        &mut h,
        "const $ = (id) => document.getElementById(id);
         const name = (f) => { try { f(); return 'none'; } catch (e) { return e.name; } };
         const read = ['d', 'm', 'w', 't', 'l', 'n'].map((id) => { const v = $(id).valueAsDate; return v === null ? null : v.toISOString(); });
         const at = new Date(Date.UTC(2000, 11, 31, 23, 59, 30));
         for (const id of ['d', 'm', 'w', 't']) $(id).valueAsDate = at;
         const written = ['d', 'm', 'w', 't'].map((id) => $(id).value);
         $('d').valueAsDate = null;
         $('m').valueAsDate = new Date(NaN);
         // A script cannot make an object look like a Date.
         const fake = { getTime: () => 0, __proto__: Date.prototype };
         return [read, written, $('d').value, $('m').value, name(() => { $('w').valueAsDate = fake; }), name(() => { $('w').valueAsDate = 5; }),
           name(() => { $('n').valueAsDate = at; }), name(() => { $('l').valueAsDate = at; })];",
    );
    assert_eq!(
        out,
        r#"[["2024-02-29T00:00:00.000Z","2024-02-01T00:00:00.000Z","2024-02-26T00:00:00.000Z","1970-01-01T13:45:00.000Z",null,null],["2000-12-31","2000-12","2000-W52","23:59:30"],"","","TypeError","TypeError","InvalidStateError","InvalidStateError"]"#
    );
}

#[test]
fn the_list_attribute_names_a_datalist() {
    let mut h = harness(
        "<body><datalist id=l><option value=a><option value=b></datalist><p id=p></p>
         <input id=a list=l><input id=b list=p><input id=c list=none><input id=d type=checkbox list=l><input id=e>",
    );
    let out = eval(
        &mut h,
        "const $ = (id) => document.getElementById(id);
         return ['a', 'b', 'c', 'd', 'e'].map((id) => { const l = $(id).list; return l === null ? null : l.id + ':' + l.options.length; });",
    );
    assert_eq!(out, r#"["l:2",null,null,null,null]"#);
}

#[test]
fn the_validity_selectors_match_controls_forms_and_field_sets() {
    let mut h = harness(
        "<body><form id=f><fieldset id=s><input id=a required><input id=b></fieldset><input id=c disabled required>
         <input id=d type=number min=1 max=3 value=2><input id=e type=number min=1 max=3 value=9><input id=g type=number value=1>
         <input id=h type=range value=5><button id=k></button><input id=r1 type=radio name=r required><input id=r2 type=radio name=r>
         <select id=m required><option value=''>none<option>one</select><textarea id=t required></textarea></form>
         <form id=f2><input id=o></form><p id=p></p>",
    );
    let out = eval(
        &mut h,
        "const $ = (id) => document.getElementById(id);
         const of = (id) => [':valid', ':invalid', ':in-range', ':out-of-range'].filter((s) => $(id).matches(s)).join('');
         return ['f', 's', 'a', 'b', 'c', 'd', 'e', 'g', 'h', 'k', 'r1', 'r2', 'm', 't', 'f2', 'o', 'p'].map(of);",
    );
    assert_eq!(
        out,
        r#"[":invalid",":invalid",":invalid",":valid","",":valid:in-range",":invalid:out-of-range",":valid",":valid:in-range",":valid",":invalid",":invalid",":invalid",":invalid",":valid",":valid",""]"#
    );
}

#[test]
fn the_styles_follow_the_validity() {
    let mut h = harness(
        "<style>input, form, fieldset { color: rgb(1, 1, 1) } :invalid { color: rgb(9, 9, 9) } :out-of-range { top: 7px }
         :invalid + span { color: rgb(5, 5, 5) }</style>
         <body><form id=f><fieldset id=s><input id=a required><span id=n></span></fieldset><input id=d type=number max=3 value=2>
         <input id=r1 type=radio name=r required><input id=r2 type=radio name=r><input id=u pattern='[a-c]+'></form><input id=x form=f>",
    );
    let read = "const $ = (id) => document.getElementById(id);
         const bad = (id) => $(id) !== null && getComputedStyle($(id)).color === 'rgb(9, 9, 9)';
         const state = () => ['f', 's', 'a', 'd', 'r1', 'r2', 'u', 'x'].filter(bad).join(' ') + '|' + getComputedStyle($('n')).color + '|' + ($('d') ? getComputedStyle($('d')).top : 'auto');";
    let step = |h: &mut Harness, change: &str| {
        let out = eval(h, &format!("{read} {change}; return state();"));
        h.settle();
        h.page.check_incremental().unwrap_or_else(|e| panic!("{change}: {e}"));
        out
    };
    assert_eq!(step(&mut h, ""), "\"f s a r1 r2|rgb(5, 5, 5)|auto\"");
    assert_eq!(step(&mut h, "$('a').value = 'x'"), "\"f r1 r2|rgb(1, 1, 1)|auto\"");
    assert_eq!(step(&mut h, "$('r2').checked = true"), "\"|rgb(1, 1, 1)|auto\"");
    assert_eq!(step(&mut h, "$('d').value = '4'"), "\"f d|rgb(1, 1, 1)|7px\"");
    assert_eq!(step(&mut h, "$('d').max = '5'"), "\"|rgb(1, 1, 1)|auto\"");
    assert_eq!(step(&mut h, "$('d').step = '3'"), "\"f d|rgb(1, 1, 1)|auto\"");
    assert_eq!(step(&mut h, "$('d').remove()"), "\"|rgb(1, 1, 1)|auto\"");
    assert_eq!(step(&mut h, "$('u').value = 'abd'"), "\"f u|rgb(1, 1, 1)|auto\"");
    assert_eq!(step(&mut h, "$('u').pattern = '[a-d]+'"), "\"|rgb(1, 1, 1)|auto\"");
    assert_eq!(step(&mut h, "$('x').setCustomValidity('no')"), "\"f x|rgb(1, 1, 1)|auto\"");
    assert_eq!(step(&mut h, "$('x').setAttribute('form', 'none')"), "\"x|rgb(1, 1, 1)|auto\"");
    assert_eq!(step(&mut h, "$('x').disabled = true"), "\"|rgb(1, 1, 1)|auto\"");
    assert_eq!(step(&mut h, "$('s').appendChild(document.createElement('input')).required = true"), "\"f s|rgb(9, 9, 9)|auto\"");
    assert_eq!(step(&mut h, "$('s').disabled = true"), "\"|rgb(1, 1, 1)|auto\"");
}

#[test]
fn a_form_does_not_submit_a_value_that_is_not_on_a_step() {
    let mut h = harness("<body><form id=f action=/go><input id=a name=a type=number step=5 min=0 value=7><input id=b type=submit></form>");
    h.click_id("b");
    let events = h.page.take_events();
    let failed = events.iter().find_map(|e| match e {
        gloria::navigate::PageEvent::ValidationFailed { problem, message, .. } => Some((*problem, message.clone())),
        _ => None,
    });
    assert_eq!(failed, Some((gloria::forms::ValidationProblem::StepMismatch, "Enter a valid value. The two nearest values are 5 and 10.".to_string())));
}
