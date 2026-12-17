//! A script of input steps for a page. The development command and tests use it to operate a page without a window.
//!
//! The steps have `;` or a line break between them:
//!
//! - `click X,Y`, `dblclick X,Y`, `down X,Y`, `up X,Y`, `move X,Y`: the primary button of the pointer.
//! - `drag X,Y X,Y`: a press at the first place, a move, and a release at the second place. It selects text, or it
//!   drags the selection, a link, an image, or a draggable element.
//! - `dropfile X,Y PATH...`, `droptext X,Y TEXT`: a drop of local files or of text from outside of the page
//!   (`Page::drop_content`).
//! - `tap X,Y`: a finger touches the screen and leaves it at one place.
//! - `doubletap X,Y`: two fast taps. `longpress X,Y`: a finger that stays for 600 ms.
//! - `rightclick X,Y`: the secondary button of the pointer.
//! - `swipe X,Y X,Y`: a finger moves from the first place to the second place in five steps.
//! - `pinch X,Y FACTOR`: two fingers with their middle at the place change their distance by the factor. The
//!   scale changes less: the first part of the move is the slop of the gesture.
//! - `touch ID start|move|end|cancel X,Y`: one event of a finger, for more than one finger.
//! - `type TEXT`: committed text. The text is the rest of the step, so it cannot contain `;`.
//! - `compose TEXT`: the text that an input method composes. `compose` without text ends the composition.
//! - `key NAME`: a key with its modifiers, for example `Tab`, `Shift+Tab`, `Ctrl+a`, `Enter`.
//! - `pick VALUE`: the value of a picker of the host for the control with the focus (`Page::set_picked_value`).
//! - `files PATH...`: reads local files and gives them to the file control that asked for a picker last
//!   (`Page::set_picked_files`). Without a path, the user closed the picker.
//! - `find TEXT`: starts a text search (`Page::find`) and prints its result. `findnext` and `findprev` go to the next
//!   match and to the match before, and `findend` ends the search and selects the active match.
//! - `info`: prints the icons, the theme color, and the manifest (`Page::page_info`).
//! - `icon N SIZE FILE.png`: loads the icon with the number N of `info` (the first one is 1) and writes it to a file.
//! - `eval FILE.js`: runs a file as a script of the page and prints an error of it.
//! - `check`: compares the state of the page with an update from nothing (`Page::check_incremental`) and prints the result.
//! - `wheel X,Y DY`: the wheel at a place. A positive number scrolls down.
//! - `wait MS`: moves the clock.
//! - `back`, `forward`, `reload`: the session history.
//! - `shot FILE.png`: paints the viewport to a file.

use std::path::Path;

use gloria::find::FindOptions;
use gloria::host::ManualClock;
use gloria::input::{parse_key, DragContent, DropEffect, PickedFile, PickerKind};
use gloria::navigate::PageEvent;
use gloria::page::{InputEvent, Page, PointerButton, TouchPhase};

use crate::{render_page, save_image, save_png, SharedText};

/// Pumps a page until no request is open, the display list is current, and no task of a worker is suspended.
pub fn settle(page: &mut Page) {
    let mut rounds = 0;
    // A long task of a worker runs in slices: the page runs it to its end. The budget of a task ends it.
    for _ in 0..1_000_000 {
        let pump = page.pump();
        if page.has_suspended_task() {
            continue;
        }
        rounds += 1;
        if rounds == 64 || (!pump.loading && !pump.needs_paint) {
            break;
        }
    }
}

fn point(text: Option<&str>, step: &str) -> Result<(f32, f32), String> {
    let parsed = text.and_then(|t| t.split_once(',')).and_then(|(x, y)| Some((x.trim().parse().ok()?, y.trim().parse().ok()?)));
    parsed.ok_or_else(|| format!("`{step}` needs a place X,Y"))
}

/// Runs a text search to its end and prints the result.
fn print_find(page: &mut Page) {
    settle(page);
    if let Some(r) = page.find_result() {
        println!("find: {} of {}{}", r.active.unwrap_or(0), r.matches, if r.limited { " or more" } else { "" });
    }
}

fn number(text: Option<&str>, step: &str) -> Result<f64, String> {
    text.and_then(|t| t.parse().ok()).ok_or_else(|| format!("`{step}` needs a number"))
}

/// A local file as the host gives it to the page. The type comes from the suffix of the name.
pub fn read_file(path: &str) -> Result<PickedFile, String> {
    let bytes = std::fs::read(path).map_err(|error| format!("{path}: {error}"))?;
    let time = std::fs::metadata(path).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    let mime_type = match path.rsplit('.').next().unwrap_or("") {
        "txt" => "text/plain",
        "html" => "text/html",
        "json" => "application/json",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "pdf" => "application/pdf",
        _ => "",
    };
    let name = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(PickedFile { name, mime_type: mime_type.to_string(), last_modified: time.map_or(0.0, |t| t.as_millis() as f64), bytes })
}

/// Runs the steps of a script. `clock` must be the clock of the page. `text` is the Text interface of the page.
pub fn run_script(page: &mut Page, text: &SharedText, clock: &ManualClock, script: &str) -> Result<(), String> {
    for step in script.split([';', '\n']).map(str::trim).filter(|s| !s.is_empty() && !s.starts_with('#')) {
        let (name, rest) = step.split_once(char::is_whitespace).map_or((step, ""), |(n, r)| (n, r.trim_start()));
        let mut words = rest.split_ascii_whitespace();
        let press = |page: &mut Page, (x, y): (f32, f32)| {
            page.handle_event(InputEvent::PointerMove { x, y });
            page.handle_event(InputEvent::PointerDown { x, y, button: PointerButton::Primary });
            settle(page);
        };
        let release = |page: &mut Page, (x, y): (f32, f32)| {
            page.handle_event(InputEvent::PointerUp { x, y, button: PointerButton::Primary });
            settle(page);
        };
        match name {
            "click" | "dblclick" => {
                let at = point(words.next(), step)?;
                // A click is not the second press of a double click of the step before it.
                clock.advance(1000.0);
                press(page, at);
                release(page, at);
                if name == "dblclick" {
                    clock.advance(100.0);
                    press(page, at);
                    release(page, at);
                }
            }
            "down" => {
                clock.advance(1000.0);
                press(page, point(words.next(), step)?);
            }
            "up" => release(page, point(words.next(), step)?),
            "move" => {
                let (x, y) = point(words.next(), step)?;
                page.handle_event(InputEvent::PointerMove { x, y });
            }
            "drag" => {
                let from = point(words.next(), step)?;
                let (x, y) = point(words.next(), step)?;
                clock.advance(1000.0);
                press(page, from);
                page.handle_event(InputEvent::PointerMove { x, y });
                release(page, (x, y));
            }
            "tap" => {
                let (x, y) = point(words.next(), step)?;
                for phase in [TouchPhase::Start, TouchPhase::End] {
                    page.handle_event(InputEvent::Touch { id: 0, x, y, phase });
                    settle(page);
                }
            }
            "doubletap" => {
                let (x, y) = point(words.next(), step)?;
                for phase in [TouchPhase::Start, TouchPhase::End, TouchPhase::Start, TouchPhase::End] {
                    page.handle_event(InputEvent::Touch { id: 0, x, y, phase });
                    settle(page);
                }
            }
            "longpress" => {
                let (x, y) = point(words.next(), step)?;
                page.handle_event(InputEvent::Touch { id: 0, x, y, phase: TouchPhase::Start });
                settle(page);
                // The first `pump` after the 500 ms waits 16 ms for an `End` that is late.
                for ms in [584.0, 16.0] {
                    clock.advance(ms);
                    settle(page);
                }
                page.handle_event(InputEvent::Touch { id: 0, x, y, phase: TouchPhase::End });
            }
            "rightclick" => {
                let (x, y) = point(words.next(), step)?;
                let button = PointerButton::Secondary;
                page.handle_event(InputEvent::PointerDown { x, y, button });
                page.handle_event(InputEvent::PointerUp { x, y, button });
            }
            "pinch" => {
                let (x, y) = point(words.next(), step)?;
                let factor = number(words.next(), step)? as f32;
                if factor <= 0.0 {
                    return Err(format!("`{step}` needs a factor that is more than 0"));
                }
                // The larger distance is 200 pixels, so that the fingers stay near the place.
                let (from, to) = if factor > 1.0 { (100.0 / factor, 100.0) } else { (100.0, 100.0 * factor) };
                for i in 0..=6 {
                    let half = from + (to - from) * i.min(5) as f32 / 5.0;
                    let phase = match i {
                        0 => TouchPhase::Start,
                        6 => TouchPhase::End,
                        _ => TouchPhase::Move,
                    };
                    for (id, side) in [(0, -half), (1, half)] {
                        page.handle_event(InputEvent::Touch { id, x: x + side, y, phase });
                        settle(page);
                    }
                }
            }
            "swipe" => {
                let (x, y) = point(words.next(), step)?;
                let (to_x, to_y) = point(words.next(), step)?;
                page.handle_event(InputEvent::Touch { id: 0, x, y, phase: TouchPhase::Start });
                for i in 1..=5 {
                    let part = i as f32 / 5.0;
                    page.handle_event(InputEvent::Touch { id: 0, x: x + (to_x - x) * part, y: y + (to_y - y) * part, phase: TouchPhase::Move });
                    settle(page);
                }
                page.handle_event(InputEvent::Touch { id: 0, x: to_x, y: to_y, phase: TouchPhase::End });
            }
            "touch" => {
                let id = words.next().and_then(|w| w.parse().ok()).ok_or_else(|| format!("`{step}` needs the number of a finger"))?;
                let phase = match words.next() {
                    Some("start") => TouchPhase::Start,
                    Some("move") => TouchPhase::Move,
                    Some("end") => TouchPhase::End,
                    Some("cancel") => TouchPhase::Cancel,
                    _ => return Err(format!("`{step}` needs start, move, end, or cancel")),
                };
                let (x, y) = point(words.next(), step)?;
                page.handle_event(InputEvent::Touch { id, x, y, phase });
            }
            "type" => page.handle_event(InputEvent::Text(rest.to_string())),
            "compose" if rest.is_empty() => page.handle_event(InputEvent::CompositionEnd),
            "compose" => page.handle_event(InputEvent::Composition { text: rest.to_string(), cursor: rest.len() }),
            "key" => {
                let (key, modifiers) = parse_key(rest).ok_or_else(|| format!("`{step}` does not name a key"))?;
                page.handle_event(InputEvent::KeyDown { key: key.clone(), modifiers });
                page.handle_event(InputEvent::KeyUp { key, modifiers });
            }
            "pick" => {
                let node = page.focused().ok_or_else(|| format!("`{step}`: no control has the focus"))?;
                if !page.set_picked_value(node, rest) {
                    return Err(format!("`{step}`: the control does not take the value"));
                }
            }
            "files" => {
                let asked = page.take_events().into_iter().rev().find_map(|e| match e {
                    PageEvent::PickerRequested { node, kind: PickerKind::Files { .. }, .. } => Some(node),
                    _ => None,
                });
                let node = asked.ok_or_else(|| format!("`{step}`: no file control asked for a picker"))?;
                let files = words.map(read_file).collect::<Result<Vec<_>, _>>()?;
                let taken = if files.is_empty() { page.cancel_picker(node) } else { page.set_picked_files(node, files) };
                if !taken {
                    return Err(format!("`{step}`: the control does not take the files"));
                }
            }
            "dropfile" | "droptext" => {
                let (x, y) = point(words.next(), step)?;
                let mut content = DragContent::default();
                if name == "dropfile" {
                    content.files = words.map(read_file).collect::<Result<_, _>>()?;
                } else {
                    let text = rest.split_once(char::is_whitespace).map_or("", |(_, t)| t.trim_start());
                    content.data.push(("text/plain".to_string(), text.to_string()));
                }
                if page.drop_content(x, y, content) == DropEffect::None {
                    return Err(format!("`{step}`: the place takes no drop"));
                }
            }
            "wheel" => {
                let (x, y) = point(words.next(), step)?;
                let dy = number(words.next(), step)? as f32;
                page.handle_event(InputEvent::Wheel { x, y, dx: 0.0, dy });
            }
            "find" => {
                page.find(rest, FindOptions::default());
                print_find(page);
            }
            "findnext" | "findprev" => {
                page.find_next(step.starts_with("findprev"));
                print_find(page);
            }
            "findend" => page.end_find(true),
            "info" => {
                let info = page.page_info();
                for (i, icon) in info.icons.iter().enumerate() {
                    println!("icon {}: {icon:?}", i + 1);
                }
                println!("theme color: {:?}", info.theme_color);
                println!("manifest: {:?}", info.manifest);
            }
            "icon" => {
                let n = number(words.next(), step)? as usize;
                let size = number(words.next(), step)? as u32;
                let file = words.next().ok_or_else(|| format!("`{step}` needs a file"))?;
                let icon = page.page_info().icons.into_iter().nth(n.wrapping_sub(1)).ok_or_else(|| format!("`{step}`: the page has no icon with this number"))?;
                page.request_icon(&icon.url, size);
                for _ in 0..1000 {
                    if !page.pump().loading {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                let image = page.take_icon(&icon.url).ok_or_else(|| format!("{}: the icon did not load", icon.url))?;
                save_image(&image, Path::new(file)).map_err(|error| format!("{file}: {error}"))?;
            }
            "eval" => {
                let code = std::fs::read_to_string(rest).map_err(|error| format!("{rest}: {error}"))?;
                if let Err(error) = page.eval(&code) {
                    println!("{rest}: {error}");
                }
            }
            "check" => println!("check: {}", page.check_incremental().err().unwrap_or_else(|| "ok".to_string())),
            "wait" => clock.advance(number(words.next(), step)?),
            "back" => page.go_back(),
            "forward" => page.go_forward(),
            "reload" => page.reload(),
            "shot" => {
                settle(page);
                let pixmap = render_page(page, text);
                save_png(&pixmap, Path::new(rest)).map_err(|error| format!("{rest}: {error}"))?;
            }
            _ => return Err(format!("`{step}` is not a step")),
        }
        settle(page);
    }
    Ok(())
}
