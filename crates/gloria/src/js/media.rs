//! The native functions of the media elements (`media.js`). The algorithms are in `crate::media`.

use super::{arg, core, string, with_core, R};
use crate::dom::{self, DomTree, NodeId};
use crate::host::CanPlay;
use crate::media::webvtt::{self, Align, Token};
use crate::media::{self, flush};
use crate::page::{Core, LoadOptions, Page, Pending};
use gloria_js::{JsResult, ObjId, Value, Vm};

/// The media element of an argument. Each other value gives a TypeError.
fn element(vm: &mut Vm, v: Value) -> JsResult<NodeId> {
    match NodeId::from_value(vm, v).filter(|n| media::is_media(vm, *n)) {
        Some(n) => Ok(n),
        None => vm.type_err("Illegal invocation"),
    }
}

/// Runs a function with the state of the document of the element, after the work of the notes. `None`: no page shows the
/// document, so the element does not load and does not play.
fn on<T>(vm: &mut Vm, n: NodeId, f: impl FnOnce(&mut Vm, &mut Core) -> T) -> Option<T> {
    let out = with_core(vm, |vm, core| {
        crate::frames::with_document_of(vm, core, n, |vm, core| {
            (vm.document_of(n) == vm.document() && !core.dead).then(|| {
                flush(vm, core);
                f(vm, core)
            })
        })
    });
    let out = out.flatten().flatten();
    // The functions of a frame that went away do nothing for an element that another document shows now.
    if out.is_none() && !dom::is_shown(vm, n) {
        media::reset(vm, n);
    }
    out
}

fn ranges(vm: &mut Vm, list: Vec<(f64, f64)>) -> Value {
    let list = list.into_iter().flat_map(|(a, b)| [Value::num(a), Value::num(b)]).collect();
    Value::obj(vm.new_array(list))
}

/// `$.mediaGet(element, name)`: a member of the element.
fn media_get(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let n = element(vm, arg(args, 0))?;
    let name = string(vm, arg(args, 1))?;
    match name.as_str() {
        "buffered" => {
            let list = on(vm, n, |vm, core| media::buffered(vm, core, n)).unwrap_or_default();
            return Ok(ranges(vm, list));
        }
        "seekable" => {
            let list = on(vm, n, |vm, core| media::seekable(vm, core, n)).unwrap_or_default();
            return Ok(ranges(vm, list));
        }
        "currentTime" | "ended" | "played" => {
            on(vm, n, |vm, core| media::refresh(vm, core, n));
        }
        _ => {
            on(vm, n, |_, _| ());
        }
    }
    let ends = !vm.has_attr(n, "loop");
    let e = media::state(vm, n);
    Ok(match name.as_str() {
        "paused" => Value::bool(e.paused),
        "networkState" => Value::num(e.network as f64),
        "readyState" => Value::num(e.ready as f64),
        "seeking" => Value::bool(e.seeking),
        "currentTime" => Value::num(e.time()),
        "duration" => Value::num(e.duration),
        "ended" => Value::bool(ends && e.at_end()),
        "volume" => Value::num(e.volume),
        "muted" => Value::bool(e.muted),
        "playbackRate" => Value::num(e.rate),
        "defaultPlaybackRate" => Value::num(e.default_rate),
        "preservesPitch" => Value::bool(e.preserves_pitch),
        "videoWidth" => Value::num(e.size.0 as f64),
        "videoHeight" => Value::num(e.size.1 as f64),
        "frames" => Value::num(e.frames as f64),
        "played" => {
            let list = e.played();
            ranges(vm, list)
        }
        "currentSrc" => {
            let text = e.current_src.clone();
            vm.str(&text)
        }
        "error" => match e.error.clone() {
            Some((code, message)) => {
                let message = vm.str(&message);
                Value::obj(vm.new_array(vec![Value::num(code as f64), message]))
            }
            None => Value::NULL,
        },
        _ => Value::UNDEFINED,
    })
}

/// `$.mediaSet(element, name, value)`: changes a member, or calls a method. The bindings checked the range of the value.
fn media_set(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let n = element(vm, arg(args, 0))?;
    let name = string(vm, arg(args, 1))?;
    let number = arg(args, 2).as_num().unwrap_or(0.0);
    let on_ = arg(args, 2) == Value::TRUE;
    let done = on(vm, n, |vm, core| match name.as_str() {
        "load" => media::load(vm, core, n),
        "pause" => media::pause(vm, core, n),
        "currentTime" => media::seek(vm, core, n, number),
        "volume" => media::set_volume(vm, core, n, number.clamp(0.0, 1.0)),
        "muted" => media::set_muted(vm, core, n, on_),
        "playbackRate" => media::set_rate(vm, core, n, number, false),
        "defaultPlaybackRate" => media::set_rate(vm, core, n, number, true),
        "preservesPitch" => {
            media::state(vm, n).preserves_pitch = on_;
            media::send_rate(vm, core, n);
        }
        "wantsFrame" => media::state(vm, n).wants_frame = true,
        "cues" => media::cues_changed(vm, n),
        "tracksLoad" => media::tracks_load(vm, n, on_),
        _ => {}
    });
    if done.is_none() {
        // The element of a document that no page shows keeps the values that have no effect.
        let e = media::state(vm, n);
        match name.as_str() {
            "volume" => e.volume = number.clamp(0.0, 1.0),
            "muted" => e.muted = on_,
            "playbackRate" => e.rate = number,
            "defaultPlaybackRate" => e.default_rate = number,
            "preservesPitch" => e.preserves_pitch = on_,
            _ => {}
        }
    }
    Ok(Value::UNDEFINED)
}

/// `$.mediaPlay(element)`: the number of the new promise, or an array with the name and the text of the error.
fn media_play(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let n = element(vm, arg(args, 0))?;
    let out = on(vm, n, |vm, core| media::play(vm, core, n));
    match out.unwrap_or(Err(("NotSupportedError", "The document of the element is not active."))) {
        Ok(promise) => Ok(Value::num(promise as f64)),
        Err((name, message)) => {
            let error = vec![vm.str(name), vm.str(message)];
            Ok(Value::obj(vm.new_array(error)))
        }
    }
}

/// `$.mediaCanPlay(type)`: the result of `canPlayType`.
fn media_can_play(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let mime_type = string(vm, arg(args, 0))?;
    let answer = core(vm).and_then(|c| c.media.host.as_ref().map(|h| h.can_play(&mime_type))).unwrap_or_default();
    Ok(vm.str(match answer {
        CanPlay::No => "",
        CanPlay::Maybe => "maybe",
        CanPlay::Probably => "probably",
    }))
}

/// `$.mediaShow(element, cues)`: the cues that the page paints over the video.
fn media_show(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let n = element(vm, arg(args, 0))?;
    let mut list = Vec::new();
    for cue in vm.array_elems(arg(args, 1)) {
        let parts = vm.array_elems(cue);
        let text = string(vm, arg(&parts, 0))?;
        let align = string(vm, arg(&parts, 5))?;
        let number = |i: usize| arg(&parts, i).as_num();
        list.push(webvtt::Shown {
            text: webvtt::Shown::shown(&text),
            line: number(1),
            snap: arg(&parts, 2) == Value::TRUE,
            position: number(3),
            size: number(4).unwrap_or(100.0),
            align: Align::of(&align).unwrap_or_default(),
        });
        if list.len() >= MAX_SHOWN {
            break;
        }
    }
    on(vm, n, |vm, core| media::show_cues(vm, core, n, list));
    Ok(Value::UNDEFINED)
}

/// The largest number of cues that show at one time.
const MAX_SHOWN: usize = 32;

/// `$.cueTokens(text)`: the parts of the text of a cue, each as an array.
fn cue_tokens(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let text = string(vm, arg(args, 0))?;
    vm.tick(text.len() as u64 / 8)?;
    let mut out = Vec::new();
    for token in webvtt::tokens(&text) {
        let parts: Vec<String> = match token {
            Token::Text(t) => vec!["text".into(), t],
            Token::Start(name, classes, annotation) => vec!["start".into(), name.into(), classes, annotation],
            Token::End(name) => vec!["end".into(), name.into()],
            Token::Time(t) => vec!["time".into(), timestamp(t)],
        };
        let parts = parts.iter().map(|p| vm.str(p)).collect();
        out.push(Value::obj(vm.new_array(parts)));
    }
    Ok(Value::obj(vm.new_array(out)))
}

/// The text of a time in a cue: hours, minutes, seconds, and milliseconds.
fn timestamp(seconds: f64) -> String {
    let ms = (seconds * 1000.0).round() as u64;
    format!("{:02}:{:02}:{:02}.{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

/// `$.trackLoad(element, number, src)`: starts the request for the file of a text track. False: there is no request.
fn track_load(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let n = element(vm, arg(args, 0))?;
    let number = arg(args, 1).as_num().unwrap_or(0.0) as u32;
    let src = string(vm, arg(args, 2))?;
    let started = on(vm, n, |vm, core| {
        let base = crate::net::url::Url::parse(&core.base_url, None).ok();
        let url = crate::net::url::Url::parse(&src, base.as_ref()).ok().filter(|_| !src.is_empty())?.href();
        let cors = crate::page::cors_mode(vm, n);
        let foreign = crate::frames::foreign_core(vm, core);
        if let Some((bytes, _)) = media::local_file(core, &url, foreign).ok()? {
            // The limit of a file of the network.
            if bytes.bytes().len() > webvtt::MAX_FILE_BYTES {
                return None;
            }
            core.media.tracks.push((number, core.doc_id, bytes));
            return Some(());
        }
        core.request_with(&url, Pending::Track(number), LoadOptions { cors, initiator: "track", ..Default::default() });
        Some(())
    });
    Ok(Value::bool(started.flatten().is_some()))
}

/// `$.trackCancel(number)`: the track has another URL now.
fn track_cancel(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let number = arg(args, 0).as_num().unwrap_or(0.0) as u32;
    if let Some(core) = core(vm) {
        let ids: Vec<_> = core.loads.iter().filter(|(_, l)| matches!(l.what, Pending::Track(t) if t == number)).map(|(id, _)| *id).collect();
        for id in ids {
            core.end_media_request(id);
        }
    }
    Ok(Value::UNDEFINED)
}

impl Page {
    /// The file of a text track came, or it did not load (`None`).
    pub(crate) fn track_loaded(&mut self, number: u32, file: Option<&[u8]>) {
        let cues = file.and_then(webvtt::parse);
        self.task(move |vm| {
            let file = match cues {
                None => Value::NULL,
                Some(cues) => {
                    let mut list = Vec::with_capacity(cues.len());
                    for c in cues {
                        let auto = vm.str("auto");
                        let (line, percentage) = c.line.map_or((auto, false), |(v, p)| (Value::num(v), p));
                        let texts = [&*c.id, &c.text, c.vertical, c.align.name()].map(|t| vm.str(t));
                        let values = vec![
                            texts[0],
                            Value::num(c.start),
                            Value::num(c.end),
                            texts[1],
                            texts[2],
                            line,
                            Value::bool(percentage),
                            c.position.map_or(auto, Value::num),
                            Value::num(c.size.unwrap_or(100.0)),
                            texts[3],
                        ];
                        list.push(Value::obj(vm.new_array(values)));
                    }
                    Value::obj(vm.new_array(list))
                }
            };
            super::hook(vm, "trackLoaded", &[Value::num(number as f64), file]).map(|_| ())
        });
    }
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let list: &[(&str, u32, gloria_js::NativeFn)] = &[
        ("mediaGet", 2, media_get),
        ("mediaSet", 3, media_set),
        ("mediaPlay", 1, media_play),
        ("mediaCanPlay", 1, media_can_play),
        ("mediaShow", 2, media_show),
        ("cueTokens", 1, cue_tokens),
        ("trackLoad", 3, track_load),
        ("trackCancel", 1, track_cancel),
    ];
    for (name, length, func) in list {
        vm.method(internal, name, *length, *func);
    }
}
