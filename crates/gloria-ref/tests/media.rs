//! The test media host of `gloria-ref` (`media::RawMedia`) and the page `pages/media.html`: from the bytes of a file to the
//! pixels of the picture.

use gloria::host::{CanPlay, ManualClock, MediaCommand, MediaEvent, MediaFile, MediaHost, MediaReady, MediaSource, PlayerId, TestEntropy};
use gloria::page::{Hosts, Page, Viewport};
use gloria_ref::media::{raw_media, RawMedia, VIDEO_TYPE};
use gloria_ref::{render_page, run_script, settle, CosmicText, FileNetwork, SharedText};

#[test]
fn the_player_of_the_format() {
    let clock = ManualClock::new();
    let mut host = RawMedia::new(Box::new(clock.clone()));
    assert_eq!((host.can_play("video/x-gloria-raw; x=1"), host.can_play("video/mp4")), (CanPlay::Probably, CanPlay::No));
    let id = PlayerId(1);
    assert!(host.open(id, &MediaSource { url: String::new(), mime_type: VIDEO_TYPE.to_string(), video: true }));
    let mut file = MediaFile::from_bytes(raw_media(2, 1, 100, &[vec![1; 6], vec![2; 6], vec![3; 6]]));
    assert_eq!(host.poll(id, &mut file), Some(MediaEvent::Metadata { duration: 0.3, width: 2, height: 1 }));
    assert_eq!(host.poll(id, &mut file), Some(MediaEvent::Ready(MediaReady::Enough)));
    assert_eq!(host.poll(id, &mut file), None);
    let frame = host.frame(id).expect("the first frame");
    assert_eq!((frame.rgba.as_slice(), frame.time, frame.until), ([1, 1, 1, 255, 1, 1, 1, 255].as_slice(), 0.0, 0.1));
    assert!(host.frame(id).is_none());
    host.command(id, MediaCommand::Play);
    clock.advance(150.0);
    assert_eq!((host.position(id), host.poll(id, &mut file)), (0.15, None));
    assert_eq!(host.frame(id).map(|f| f.rgba[0]), Some(2));
    clock.advance(500.0);
    assert_eq!((host.position(id), host.poll(id, &mut file), host.poll(id, &mut file)), (0.3, Some(MediaEvent::Ended), None));
    host.command(id, MediaCommand::Seek(0.0));
    assert_eq!((host.poll(id, &mut file), host.position(id)), (Some(MediaEvent::Seeked), 0.0));
    // A file that is not of the format, a file that is too short, and sizes that are too large.
    for (n, bytes) in [vec![], b"GRM1".to_vec(), vec![0xFF; 40], [b"GRM1".as_slice(), &[0xFF; 16]].concat()].into_iter().enumerate() {
        let id = PlayerId(10 + n as u64);
        assert!(host.open(id, &MediaSource { url: String::new(), mime_type: String::new(), video: true }));
        assert!(matches!(host.poll(id, &mut MediaFile::from_bytes(bytes)), Some(MediaEvent::Error(_))));
    }
}

#[test]
fn the_page_plays_the_files_that_its_script_made() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("pages/media.html");
    let text = SharedText::new(CosmicText::new());
    let clock = ManualClock::new();
    let hosts = Hosts::new(Box::new(text.clone()), Box::new(FileNetwork::new()), Box::new(clock.clone()), Box::new(TestEntropy::new()));
    let mut page = Page::new(hosts, Viewport { width: 480.0, height: 480.0, device_pixel_ratio: 1.0 });
    page.set_media_host(Box::new(RawMedia::new(Box::new(clock.clone()))));
    page.navigate(&format!("file://{}", path.display()));
    settle(&mut page);
    let eval = |page: &mut Page, code: &str| page.eval(code).expect("the script runs");
    assert_eq!(eval(&mut page, "[v.readyState, v.duration, v.videoWidth, a.readyState, a.duration, none.networkState].join()"), "4,2.8,64,4,90,3");
    let corner = eval(&mut page, "[v, w, a].map((e) => { const r = e.getBoundingClientRect(); return Math.round(r.x) + ' ' + Math.round(r.y); }).join()");
    let places: Vec<(u32, u32)> = corner.split(',').map(|p| p.split_once(' ').map(|(x, y)| (x.parse().expect("x"), y.parse().expect("y"))).expect("two numbers")).collect();
    let is_ball = |p: &tiny_skia::Pixmap, x: u32, y: u32| p.pixel(x, y).is_some_and(|c| c.red() > 200 && c.green() > 150 && c.blue() < 90);
    // The center of the ball in the first video is at (4, 24) of 64 by 48 pixels, and the scale is 3.75.
    let (x, y) = places[0];
    let first = render_page(&page, &text);
    assert!(is_ball(&first, x + 15, y + 90) && !is_ball(&first, x + 90, y + 90));
    // The control bar: a click on its play button.
    run_script(&mut page, &text, &clock, &format!("click {},{}; wait 1000", x + 20, y + 160)).expect("the steps");
    assert_eq!(eval(&mut page, "v.paused + ' ' + v.currentTime.toFixed(1) + ' ' + document.getElementById('log').textContent"), "false 1.0 64x48, 2.8 s");
    let later = render_page(&page, &text);
    assert!(is_ball(&later, x + 90, y + 90) && !is_ball(&later, x + 15, y + 90));
    if let Ok(dir) = std::env::var("GLORIA_PNG_DIR") {
        gloria_ref::save_png(&later, &std::path::Path::new(&dir).join("media.png")).expect("the PNG file is written");
    }
}
