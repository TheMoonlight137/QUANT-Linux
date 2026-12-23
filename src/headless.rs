use super::*;
pub(super) fn mock() -> App {
    let ctx = Context::default();
    let icons = layout::theme(&ctx);
    // Single frames must show the finished page.
    ctx.style_mut(|s| s.animation_time = 0.);
    let (tx, rx) = mpsc::channel();
    let a = AppHandle {
        ctx,
        hwnd: 0,
        hub: Default::default(),
        tx,
        quit: Default::default(),
        folder: Default::default(),
        intent: Default::default(),
    };
    let p = Prefs::default();
    App {
        items: catalog(false),
        last: p.clone(),
        p,
        rx,
        a,
        tray: None,
        icons,
        selected: 0,
        page: "tools".into(),
        search: String::new(),
        searching: false,
        notice: String::new(),
        rescue: Default::default(),
        limiter: Default::default(),
        tool: Default::default(),
        busy: false,
        cancel: Default::default(),
        paths: vec![],
        preview: None,
        lib: vec![],
        delete: None,
        files: Default::default(),
        auto: false,
        guide: Default::default(),
        record: Default::default(),
        deps: engine::dependencies(),
        updates: Default::default(),
        first: true,
        sync_visible: false,
        clocks: Default::default(),
        display: Default::default(),
        click_session: Default::default(),
        mixer: mixer::Panel::demo(),
        suite: Default::default(),
        phone: Default::default(),
        vision: Default::default(),
        storage: Default::default(),
        indicators: Default::default(),
        voice: Default::default(),
        narration: Default::default(),
        hello: false,
        connect: Default::default(),
        sorter: Default::default(),
        share: Default::default(),
        shot: Default::default(),
        streamdock: Default::default(),
        animate: None,
        win_synced: false,
        win_sync_tries: 0,
    }
}
#[test]
fn screens() {
    let mut a = mock();
    let ctx = a.a.ctx.clone();
    for en in [false, true] {
        a.p.en = en;
        a.items = catalog(en);
        assert_eq!(a.items.len(), 100);
        for id in ["island", "portal", "deck", "pulse", "pocket"] {
            assert!(!a.items.iter().any(|t| t["id"] == id));
        }
        for (small, size) in [
            (true, vec2(476., 300.)),
            (false, vec2(580., 340.)),
            (false, vec2(640., 410.)),
            (false, vec2(760., 500.)),
            (false, vec2(921., 600.)),
            (false, vec2(950., 630.)),
            (false, vec2(800., 520.)),
            (false, vec2(965., 659.)),
            (false, vec2(980., 660.)),
            (false, vec2(1440., 900.)),
        ] {
            a.p.compact = small;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                ..Default::default()
            };
            for name in [
                "tools",
                "favorites",
                "settings",
                "report",
                "library",
                "capture",
                "clipping",
                "tool",
            ] {
                a.page = name.to_owned();
                a.record.tab = 0;
                for i in 0..match name {
                    "tool" => a.items.len(),
                    "capture" => 3,
                    "clipping" => 4,
                    "settings" => 4,
                    _ => 1,
                } {
                    a.record.keys_page = name == "settings" && i == 1;
                    a.record.status_page = name == "settings" && i == 2;
                    a.record.look_page = name == "settings" && i == 3;
                    if matches!(name, "capture" | "clipping") {
                        a.record.tab = i;
                        a.record.advanced = true;
                        a.record.clip_advanced = true;
                        a.record.draft.mic = true;
                    }
                    if name == "tool" && (i == 0 || i == 71) {
                        continue;
                    }
                    a.selected = i;
                    a.tool = Default::default();
                    let frame = ctx.run(input.clone(), |ctx| a.draw(ctx));
                    assert!(frame.shapes.len() > 10, "{name} / {i}");
                    label_audit(&frame, name, i, size);
                }
            }
        }
    }
}
fn label_audit(frame: &FullOutput, name: &str, i: usize, size: Vec2) {
    let mut labels = Vec::<(Rect, &str)>::new();
    for paint in &frame.shapes {
        if let Shape::Text(line) = &paint.shape {
            let value = line.galley.text().trim();
            if value.is_empty() {
                continue;
            }
            let bounds = line
                .galley
                .mesh_bounds
                .translate(line.pos.to_vec2())
                .intersect(paint.clip_rect);
            if !bounds.is_positive() {
                continue;
            }
            for (previous, other) in &labels {
                let shared = bounds.intersect(*previous);
                if shared.width() > 3. && shared.height() > 3. {
                    panic!("OVERLAP {name} {i} {size:?} {other:?} {value:?}");
                }
            }
            labels.push((bounds, value));
        }
    }
}
#[test]
fn preview() {
    let Ok(path) = std::env::var("VECTRA_TEST_RENDER") else {
        return;
    };
    for small in [true, false] {
        let mut a = mock();
        let ctx = a.a.ctx.clone();
        a.p.compact = small;
        let size = if small {
            vec2(476., 300.)
        } else {
            if std::env::var_os("VECTRA_TEST_EN").is_some() {
                vec2(965., 659.)
            } else {
                vec2(980., 660.)
            }
        };
        if std::env::var_os("VECTRA_TEST_EN").is_some() {
            a.p.en = true;
            a.items = catalog(true);
        }
        a.auto = true;
        a.a.hub.ready_for_preview();
        a.p.record.keys[2] = "Semicolon".into();
        a.record.draft = a.p.record.clone();
        let mut tex = HashMap::<TextureId, ColorImage>::new();
        for (name, tab) in [
            ("tools", 0),
            ("search", 0),
            ("query", 0),
            ("empty", 0),
            ("capture", 0),
            ("clips", 3),
            ("audio", 2),
            ("video", 1),
            ("keys", 4),
            ("activity", 0),
            ("settings", 0),
            ("look", 0),
            ("screenshot", 0),
            ("tool", 0),
            ("file", 0),
            ("clicker", 0),
            ("pick", 0),
            ("points", 0),
            ("clicksettings", 0),
            ("rgb", 0),
            ("profiles", 0),
            ("report", 0),
            ("library", 0),
            ("confirm", 0),
            ("rename", 0),
            ("player", 0),
            ("notice", 0),
            ("converter", 0),
            ("online", 0),
            ("platforms", 0),
            ("contrast", 0),
            ("password", 0),
            ("timer", 0),
            ("watch", 0),
            ("sample", 0),
            ("frame", 0),
            ("units", 0),
            ("case", 0),
            ("finder", 0),
            ("display", 0),
            ("mixer", 0),
            ("mic", 0),
            ("boost", 0),
            ("high", 0),
            ("listen", 0),
            ("monitor", 0),
            ("phone", 0),
            ("sharing", 0),
            ("voice", 0),
            ("wifimic", 0),
            ("wificam", 0),
            ("touchpad", 0),
            ("clipboard", 0),
            ("second", 0),
            ("ocr", 0),
            ("translate", 0),
            ("disk", 0),
            ("uninstall", 0),
            ("disklist", 0),
            ("area", 0),
            ("region", 0),
            ("reply", 0),
            ("shot", 0),
            ("pairing", 0),
            ("clipping", 0),
            ("narration", 0),
            ("instagramvideo", 0),
            ("instagramaudio", 0),
            ("fit", 0),
            ("voicesplit", 0),
            ("reframe", 0),
            ("duplicate", 0),
            ("restore", 0),
            ("limiter", 0),
            ("downloads", 0),
            ("hello", 0),
            ("updated", 0),
            ("link", 0),
            ("sorter", 0),
            ("rules", 0),
            ("editrule", 0),
            ("review", 0),
            ("hover", 0),
            ("welcome", 0),
            ("guide1", 0),
            ("guide2", 0),
            ("guide3", 0),
            ("recording_status", 0),
        ] {
            if let Ok(filter) = std::env::var("QUANT_PREVIEWS")
                && !filter.split(',').any(|item| item == name) {
                continue;
            }
            if name != "tools" && std::env::var_os("QUANT_MENU_ONLY").is_some() {
                continue;
            }
            a.guide = Default::default();
            if name == "welcome" || name.starts_with("guide") {
                a.guide.start();
                a.guide.step = name.chars().last().unwrap().to_digit(10).unwrap_or(0) as usize;
                a.guide.started = Some(ctx.input(|i| i.time) - 1.);
            }
            if name == "recording_status" {
                a.a.hub.recording_for_preview();
            }
            a.page = if a.guide.open || matches!(name, "hover" | "recording_status") {
                "tools"
            } else if name == "keys" {
                "settings"
            } else if name == "clips" {
                "clipping"
            } else if tab != 0 {
                "capture"
            } else if matches!(
                name,
                "file"
                    | "clicker"
                    | "pick"
                    | "points"
                    | "clicksettings"
                    | "rgb"
                    | "profiles"
                    | "converter"
                    | "online"
                    | "contrast"
                    | "password"
                    | "timer"
                    | "watch"
                    | "sample"
                    | "frame"
                    | "units"
                    | "case"
                    | "finder"
                    | "display"
                    | "mixer"
                    | "mic"
                    | "boost"
                    | "high"
                    | "listen"
                    | "monitor"
                    | "phone"
                    | "sharing"
                    | "voice"
                    | "narration"
                    | "instagramvideo"
                    | "instagramaudio"
                    | "fit" | "voicesplit" | "reframe" | "duplicate" | "restore" | "limiter" | "downloads"
                    | "wifimic"
                    | "wificam"
                    | "touchpad"
                    | "clipboard"
                    | "second"
                    | "ocr"
                    | "translate"
                    | "region"
                    | "disk"
                    | "uninstall"
                    | "disklist"
                    | "area"
                    | "reply"
                    | "shot"
                    | "pairing"
                    | "link"
                    | "sorter"
                    | "rules"
                    | "editrule"
                    | "review"
            ) {
                "tool"
            } else {
                name
            }
            .to_owned();
            a.p.category = usize::from(name == "platforms");
            if name == "platforms" { a.page = "tools".into(); }
            a.searching = matches!(name, "search" | "query" | "empty");
            if a.searching {
                a.page = "tools".into();
                ctx.memory_mut(|m| m.request_focus(Id::new("tool-search")));
            }
            a.search = match name {
                "query" => "video",
                "empty" => "xyzabc",
                _ => "",
            }
            .into();
            a.record.keys_page = name == "keys";
            a.record.look_page = name == "look";
            if name == "look" {
                a.page = "settings".into();
            }
            a.record.status_page = name == "activity";
            if a.record.status_page {
                a.page = "settings".into();
            }
            a.record.tab = tab;
            a.selected = match name {
                "file" => 20,
                "clicker" | "pick" | "points" | "clicksettings" => 1,
                "rgb" | "profiles" => 65,
                "converter" => 8,
                "online" => 9,
                "contrast" => 5,
                "password" => 56,
                "timer" => 63,
                "watch" => 62,
                "sample" => 2,
                "frame" => 17,
                "units" => 60,
                "case" => 51,
                "finder" => 2,
                "display" => 65,
                "mixer" => 66,
                "mic" | "boost" | "high" | "listen" | "monitor" => 67,
                "phone" | "sharing" => 68,
                "voice" => 72,
                "narration" => 83,
                "instagramvideo" => 84,
                "instagramaudio" => 85,
                "fit" => 86,
                "voicesplit" => 87,
                "reframe" => 88,
                "duplicate" => 89,
                "restore" => 90,
                "limiter" | "downloads" => 91,
                "screenshot" => 98,
                "wifimic" => 73,
                "wificam" => 74,
                "touchpad" => 75,
                "clipboard" => 76,
                "second" => 77,
                "ocr" => 78,
                "disk" | "disklist" => 81,
                "uninstall" => 82,
                "translate" | "area" | "region" | "reply" | "shot" => 80,
                "pairing" => 77,
                "link" => 69,
                "sorter" | "rules" | "editrule" | "review" => 70,
                _ => 61,
            };
            a.limiter.demo(name == "downloads");
            if name == "limiter" { a.limiter.preview_traffic(); }
            a.mixer.stop_listening();
            a.hello = name == "hello";
            a.updates.updated = name == "updated";
            if name == "high" {
                a.mixer.high_example();
            }
            if name == "boost" {
                a.mixer.draft_example();
            }
            if name == "listen" || name == "monitor" {
                a.mixer.listen_tab(name == "monitor");
            }
            a.phone.demo(name == "sharing");
            a.suite.demo(name, &mut a.p.suite);
            a.connect.demo = name == "pairing";
            a.vision.demo(&ctx, name);
            a.storage.demo(name);
            a.sorter.demo(name, a.p.en);
            a.tool = Default::default();
            a.display.tab = match name {
                "rgb" => 1,
                "profiles" => 2,
                _ => 0,
            };
            a.p.display.presets = vec![("Example".into(), Default::default())];
            a.click_session = clicker::Session {
                picking: name == "pick",
                tab: usize::from(name == "clicksettings"),
                ..Default::default()
            };
            a.p.plan.points = if matches!(name, "pick" | "points" | "clicksettings") {
                vec![
                    clicker::Point {
                        x: 218,
                        y: 782,
                        delay: 125,
                    },
                    clicker::Point {
                        x: -1410,
                        y: 1063,
                        delay: 250,
                    },
                ]
            } else {
                vec![]
            };
            if name == "sample" {
                a.tool.sample(&ctx);
            }
            a.delete = None;
            a.preview = None;
            a.files = Default::default();
            a.notice.clear();
            if matches!(name, "library" | "confirm" | "rename" | "player" | "notice") {
                a.page = "library".into();
                if name == "confirm" {
                    a.delete = Some(0)
                }
                if name == "rename" {
                    a.files.rename = Some((0, "Clip 001".into()))
                }
                if name == "player" {
                    a.preview = Some(media::Preview::demo())
                }
                if name == "notice" {
                    a.notice = record::message(a.p.en, "missing")
                }
                a.lib = ["Clip 001.mp4","Long example of a clip filename to test truncation and spacing 2026-12-12 21-45.mp4"].into_iter().map(|name|engine::Entry { name:name.into(),path:Default::default(),size:15728640,modified:1797246000000,kind:"video"}).collect();
                if name == "library" {
                    a.lib[0].kind = "clip";
                    a.files.sample_video(&ctx, &a.lib);
                }
            }
            for _ in 0..3 {
                let f = ctx.run(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                        events: vec![eframe::egui::Event::PointerMoved(if name == "search" {
                            pos2(size.x - 25., 25.)
                        } else if name == "hover" {
                            if small {
                                pos2(210., 100.)
                            } else {
                                pos2(265., 160.)
                            }
                        } else {
                            pos2(1., 1.)
                        })],
                        predicted_dt: 0.14,
                        ..Default::default()
                    },
                    |ctx| {
                        a.draw(ctx);
                        if name == "updated" {
                            a.updates.tick(ctx, a.p.en, false, false);
                        }
                    },
                );
                // The update notice is a modal over the page.
                if name != "updated" {
                    label_audit(&f, name, a.selected, size);
                }
                let img = raster(&ctx, f, size, &mut tex);
                img.save(Path::new(&path).join(format!("{name}-{small}.png")))
                    .unwrap();
            }
        }
    }
}
#[test]
fn navigation_without_window() {
    let mut a = mock();
    let ctx = a.a.ctx.clone();
    let frame = |app: &mut App, p: Option<(f32, f32, bool)>| {
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(476., 300.))),
            ..Default::default()
        };
        if let Some((x, y, pressed)) = p {
            let pos = pos2(x, y);
            input.events = vec![
                eframe::egui::Event::PointerMoved(pos),
                eframe::egui::Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ]
        }
        let _ = ctx.run(input, |ctx| app.draw(ctx));
    };
    frame(&mut a, None);
    let click = |app: &mut App, x, y| {
        frame(app, Some((x, y, true)));
        frame(app, Some((x, y, false)));
        frame(app, None);
    };
    click(&mut a, 446., 97.);
    assert!(a.p.favs.contains("capture"));
    click(&mut a, 58., 87.);
    assert_eq!(a.page, "favorites");
    click(&mut a, 55., 56.);
    assert_eq!(a.page, "tools");
    click(&mut a, 52., 277.);
    assert_eq!(a.page, "tools");
    assert!(a.p.en);
    click(&mut a, 52., 277.);
    assert!(!a.p.en);
    click(&mut a, 55., 56.);
    click(&mut a, 235., 60.);
    assert_eq!(a.p.category, 1);
    for (index, site) in [
        "yt", "tiktok", "twitch", "kick", "instagram", "streamable", "dailymotion", "twitter",
    ].iter().enumerate() {
        click(&mut a, 180. + (index % 4) as f32 * 81., 98. + (index / 4) as f32 * 48.);
        assert_eq!(a.p.group, index);
        for (mode, y) in [("video", 194.), ("audio", 239.)] {
            click(&mut a, 216., y);
            assert_eq!(a.page, "tool");
            assert_eq!(a.items[a.selected]["id"], format!("{site}{mode}"));
            click(&mut a, 150., 20.);
            assert_eq!(a.page, "tools");
        }
    }
    click(&mut a, 180., 98.);
    click(&mut a, 216., 194.);
    assert_eq!(a.page, "tool");
    assert_eq!(a.items[a.selected]["id"], "ytvideo");
    click(&mut a, 150., 20.);
    assert_eq!(a.page, "tools");
    click(&mut a, 52., 219.);
    assert_eq!(a.page, "settings");
    assert!(a.p.resume[1]);
    click(&mut a, 446., 263.);
    assert!(!a.p.resume[1]);
    click(&mut a, 202., 263.);
    assert!(a.p.resume[1]);
    a.page = "clipping".into();
    frame(&mut a, None);
    click(&mut a, 420., 60.);
    assert_eq!(a.record.tab, 3);
    click(&mut a, 431., 99.);
    assert_eq!(a.record.draft.seconds, 120);
    assert_eq!(a.p.record.seconds, 120);
    assert!(!a.record.clip_advanced);
    assert!(a.p.record.eco_replay);
    frame(&mut a, None);
    click(&mut a, 388., 18.);
    assert!(!a.p.compact);
}
#[test]
fn stale_window_cannot_restart_monitor_capture() {
    let mut app = mock();
    app.p.record.window = 123;
    *app.a.intent.lock().unwrap() = [true, true];
    app.setup();
    assert!(app.record.needs_source);
    assert!(!app.a.hub.active());
}

#[test]
fn search_input_navigation_and_clear() {
    use eframe::egui::Event as E;
    let key = |key, modifiers| E::Key {
        key,
        modifiers,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
    };
    for (small, size, lens, clear) in [
        (true, vec2(476., 300.), 329., 350.),
        (false, vec2(980., 660.), 672., 676.),
    ] {
        let mut a = mock();
        a.p.compact = small;
        let ctx = a.a.ctx.clone();
        let frame = |app: &mut App, events: Vec<E>| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| app.draw(ctx));
        };
        let click = |app: &mut App, x: f32, y: f32| {
            let pos = pos2(x, y);
            for pressed in [true, false] {
                frame(
                    app,
                    vec![
                        E::PointerMoved(pos),
                        E::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ],
                );
            }
            frame(app, vec![]);
        };
        let y = if small { 22. } else { 40. };
        frame(&mut a, vec![]);
        click(&mut a, lens, y);
        assert!(a.searching);
        frame(&mut a, vec![E::Text("abc".into())]);
        assert_eq!(a.search, "abc");
        click(&mut a, clear, y);
        assert!(a.searching && a.search.is_empty());
        frame(&mut a, vec![E::Text("abc".into())]);
        assert_eq!(a.search, "abc");
        frame(&mut a, vec![key(Key::K, Modifiers::CTRL)]);
        frame(&mut a, vec![E::Text("procenta".into())]);
        assert_eq!(a.search, "procenta");
        frame(&mut a, vec![key(Key::Enter, Modifiers::NONE)]);
        assert_eq!(a.page, "tool");
        assert_eq!(a.items[a.selected]["id"], "percent");
        frame(&mut a, vec![key(Key::K, Modifiers::CTRL)]);
        frame(&mut a, vec![E::Text("neexistujici".into())]);
        frame(&mut a, vec![key(Key::Enter, Modifiers::NONE)]);
        assert!(a.searching);
        frame(&mut a, vec![key(Key::Escape, Modifiers::NONE)]);
        assert!(!a.searching && a.search.is_empty());
        frame(&mut a, vec![]);
        if !small {
            click(&mut a, 347., 247.);
            assert_eq!(a.items[a.selected]["id"], "narration");
            assert_eq!(a.page, "tool");
        }
    }
}
#[test]
fn czech_search_matches_all_terms() {
    let tools = catalog(false);
    assert!(super::layout::matches_query(&tools[0], "zaznam zvuk"));
    assert!(!super::layout::matches_query(&tools[0], "zaznam hesla"));
}
#[test]
fn search_cards_and_scrollbar_keep_their_space() {
    use eframe::egui::{Event as E, epaint::Shape};
    for (small, size, top) in [
        (true, vec2(476., 300.), 45.),
        (false, vec2(965., 659.), 81.),
    ] {
        let mut a = mock();
        a.p.compact = small;
        a.searching = true;
        let ctx = a.a.ctx.clone();
        let render = |app: &mut App, events: Vec<E>| {
            let f = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                    events,
                    predicted_dt: 0.1,
                    ..Default::default()
                },
                |ctx| app.draw(ctx),
            );
            let mut y = None;
            let mut handle = None;
            for op in f.shapes {
                match op.shape {
                    Shape::Text(sh) if sh.galley.text() == "Nahrávání" => {
                        y = Some(sh.pos.y);
                    }
                    Shape::Rect(sh)
                        if sh.rect.right() > size.x - 6.
                            && sh.rect.width() < 9.
                            && sh.rect.height() >= 22. =>
                    {
                        handle = Some(sh.rect)
                    }
                    _ => {}
                }
            }
            (y, handle)
        };
        render(&mut a, vec![]);
        let (first, handle) = render(&mut a, vec![]);
        let handle = handle.expect("scrollbar in outer gutter");
        assert!(first.unwrap() > top);
        let pos = handle.center();
        let btn = |pos, pressed| E::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        render(&mut a, vec![E::PointerMoved(pos), btn(pos, true)]);
        let end = pos2(pos.x, size.y - 25.);
        render(&mut a, vec![E::PointerMoved(end)]);
        render(&mut a, vec![btn(end, false)]);
        let scrolled = render(&mut a, vec![]);
        assert!(scrolled.0.is_none());
        a.search = "zaznam zvuk".into();
        let reset = render(&mut a, vec![]);
        assert_eq!(reset.0, first);
    }
}

fn pointer_frame(app: &mut App, pt: Pos2, pressed: Option<bool>) -> FullOutput {
    use eframe::egui::Event as E;
    let size = if app.p.compact {
        vec2(476., 300.)
    } else {
        vec2(980., 660.)
    };
    let mut events = vec![E::PointerMoved(pt)];
    if let Some(pressed) = pressed {
        events.push(E::PointerButton {
            pos: pt,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        });
    }
    app.a.ctx.clone().run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events,
            predicted_dt: 0.1,
            ..Default::default()
        },
        |ctx| app.draw(ctx),
    )
}
fn hover_texts(app: &mut App, pt: Pos2, frames: usize) -> Vec<String> {
    for _ in 1..frames {
        pointer_frame(app, pt, None);
    }
    pointer_frame(app, pt, None)
        .shapes
        .into_iter()
        .filter_map(|s| match s.shape {
            Shape::Text(t) => Some(t.galley.text().to_owned()),
            _ => None,
        })
        .collect()
}
#[test]
fn no_repeated_tooltips_on_visible_text() {
    for small in [true, false] {
        let mut a = mock();
        a.p.compact = small;
        let idle = pos2(1., 1.);
        let baseline = hover_texts(&mut a, idle, 4);
        for p in if small {
            [
                pos2(176., 22.),
                pos2(271., 23.),
                pos2(449., 100.),
                pos2(232., 108.),
            ]
        } else {
            [
                pos2(270., 40.),
                pos2(450., 40.),
                pos2(432., 157.),
                pos2(252., 228.),
            ]
        } {
            assert_eq!(baseline, hover_texts(&mut a, p, 15), "extra text at {p:?}");
        }
        let flag = if small {
            pos2(417., 100.)
        } else {
            pos2(514., 157.)
        };
        assert_eq!(baseline, hover_texts(&mut a, flag, 3));
        assert!(
            hover_texts(&mut a, flag, 14)
                .iter()
                .any(|s| s == "Nahlásit chybu")
        );
        a.p.notes.insert("capture".to_string(), "test".to_string());
        assert!(
            hover_texts(&mut a, flag, 16)
                .iter()
                .any(|s| s == "Upravit poznámku")
        );
        a.page = "settings".into();
        a.p.folder = "C:/Clips".into();
        let base = hover_texts(&mut a, idle, 4);
        let path = if small {
            pos2(168., 147.)
        } else {
            pos2(265., 260.)
        };
        assert_eq!(base, hover_texts(&mut a, path, 15));
        a.page = "library".into();
        a.lib = vec![engine::Entry {
            name: "Clip 1.mp4".into(),
            kind: "video",
            path: Default::default(),
            size: 5,
            modified: 0,
        }];
        let base = hover_texts(&mut a, idle, 4);
        let file = if small {
            pos2(181., 94.)
        } else {
            pos2(278., 146.)
        };
        assert_eq!(base, hover_texts(&mut a, file, 15));
        let bin = if small {
            pos2(438., 153.)
        } else {
            pos2(928., 157.)
        };
        assert_eq!(base, hover_texts(&mut a, bin, 4));
        assert!(
            hover_texts(&mut a, bin, 12)
                .iter()
                .any(|s| s.contains("koše"))
        );
        assert_eq!(base, hover_texts(&mut a, idle, 4));
        let long_name = "Long clip title ".repeat(14) + "end.mp4";
        a.lib[0].name = long_name.clone();
        let short = hover_texts(&mut a, file, 3);
        let full = hover_texts(&mut a, file, 14);
        assert_eq!(
            short.iter().filter(|s| **s == long_name).count() + 1,
            full.iter().filter(|s| **s == long_name).count()
        );
        assert!(a.delete.is_none());
        pointer_frame(&mut a, bin, Some(true));
        pointer_frame(&mut a, bin, Some(false));
        assert_eq!(a.delete, Some(0));
        assert_eq!(a.lib.len(), 1);
    }
}
#[test]
fn card_actions_do_not_activate_the_underlying_tool() {
    for small in [true, false] {
        let mut a = mock();
        a.p.compact = small;
        let star = if small {
            pos2(450., 100.)
        } else {
            pos2(551., 167.)
        };
        let badge = if small {
            pos2(413., 100.)
        } else {
            pos2(514., 157.)
        };
        for p in [star, badge] {
            pointer_frame(&mut a, p, None);
            pointer_frame(&mut a, p, Some(true));
            pointer_frame(&mut a, p, Some(false));
            assert!(a.p.favs.contains("capture"));
            assert_eq!(a.page, if p == star { "tools" } else { "report" });
        }
    }
}

#[test]
fn public_report_uses_only_the_selected_draft() {
    for small in [true, false] {
        let mut a = mock();
        a.p.compact = small;
        a.go("report");
        a.p.notes.insert("capture".into(), "PRIVATE_NOTE".into());
        let field = if small { pos2(170., 179.) } else { pos2(300., 245.) };
        pointer_frame(&mut a, field, None);
        pointer_frame(&mut a, field, None);
        pointer_frame(&mut a, field, Some(true));
        pointer_frame(&mut a, field, Some(false));
        let out = a.a.ctx.clone().run(
            RawInput {
                events: vec![eframe::egui::Event::Text("GPU_TEST".into())],
                ..Default::default()
            },
            |ctx| a.draw(ctx),
        );
        let send = out.shapes.iter().find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text() == "Pokračovat na GitHub" => {
                Some(t.pos + t.galley.size() / 2.)
            }
            _ => None,
        }).unwrap();
        pointer_frame(&mut a, send, None);
        pointer_frame(&mut a, send, Some(true));
        let out = pointer_frame(&mut a, send, Some(false));
        let link = out.platform_output.commands.iter().find_map(|cmd| match cmd {
            OutputCommand::OpenUrl(open) => Some(&open.url),
            _ => None,
        }).expect("GitHub draft");
        assert!(link.starts_with("https://github.com/noqter/QUANT/issues/new?"));
        assert!(link.contains("GPU_TEST") && link.contains("capture"));
        assert!(!link.contains("PRIVATE_NOTE"));
        assert_eq!(a.p.notes["capture"], "PRIVATE_NOTE");
    }
}

#[test]
fn ready_clip_saves_in_one_click() {
    for small in [true, false] {
        let mut a = mock();
        a.p.compact = small;
        a.page = "clipping".into();
        a.a.hub.ready_for_preview();
        let pt = if small {
            pos2(211., 175.)
        } else {
            pos2(340., 269.)
        };
        let shown = hover_texts(&mut a, pt, 4);
        assert!(
            shown.iter().any(|s| s == "Uložit posledních 30 s"),
            "{shown:?}"
        );
        assert!(!shown.iter().any(|s| s.contains("NVENC")));
        pointer_frame(&mut a, pt, Some(true));
        pointer_frame(&mut a, pt, Some(false));
        assert_eq!(a.a.hub.view().saving, 1, "{small}");
        assert!(!a.a.hub.view().recording);
    }
}

#[test]
fn library_refresh_respects_active_file_and_fullscreen() {
    let tmp = tempfile::tempdir().unwrap();
    let first = tmp.path().join("first.mp4");
    fs::write(&first, b"example").unwrap();
    let mut a = mock();
    a.p.folder = tmp.path().to_owned();
    a.p.compact = true;
    a.go("library");
    let pt = pos2(5., 5.);
    for _ in 0..3 {
        pointer_frame(&mut a, pt, None);
    }
    a.delete = Some(0);
    let next = tmp.path().join("second.mp4");
    fs::write(&next, b"example").unwrap();
    a.a.emit("capture-saved", &next).unwrap();
    a.events();
    pointer_frame(&mut a, pt, None);
    assert_eq!(a.lib.len(), 1);
    assert_eq!(a.lib[a.delete.unwrap()].path, first);
    a.cancel_file_edit();
    pointer_frame(&mut a, pt, None);
    assert_eq!(a.lib.len(), 2);
    a.preview = Some(media::Preview::demo());
    let click = |a: &mut App, p| {
        pointer_frame(a, p, None);
        pointer_frame(a, p, Some(true));
        pointer_frame(a, p, Some(false))
    };
    let out = click(&mut a, pos2(451., 278.));
    assert!(
        out.viewport_output
            .values()
            .flat_map(|v| &v.commands)
            .any(|c| matches!(c, ViewportCommand::Fullscreen(true)))
    );
    click(&mut a, pos2(5., 105.));
    assert!(a.preview.is_some());
    let out = click(&mut a, pos2(451., 278.));
    assert!(
        out.viewport_output
            .values()
            .flat_map(|v| &v.commands)
            .any(|c| matches!(c, ViewportCommand::Fullscreen(false)))
    );
    click(&mut a, pos2(5., 105.));
    assert!(a.preview.is_none());
    assert!(first.exists() && next.exists());
}

#[test]
fn edit_then_recycle_from_compact_library() {
    let tmp = tempfile::tempdir().unwrap();
    let first = tmp.path().join("first.mp4");
    fs::write(&first, b"example").unwrap();
    let mut a = mock();
    a.p.folder = tmp.path().to_owned();
    a.p.compact = true;
    a.go("library");
    let click = |a: &mut App, p| {
        for _ in 0..3 {
            pointer_frame(a, p, None);
        }
        pointer_frame(a, p, Some(true));
        pointer_frame(a, p, Some(false));
    };
    click(&mut a, pos2(327., 151.));
    assert_eq!(a.files.rename.as_ref().unwrap().1, "first");
    a.files.rename.as_mut().unwrap().1 = "Pokus".into();
    click(&mut a, pos2(370., 198.));
    assert_eq!(a.lib[0].name, "Pokus.mp4");
    assert!(!first.exists());
    a.files.feedback = None;
    click(&mut a, pos2(436., 151.));
    assert_eq!(a.delete, Some(0));
    click(&mut a, pos2(210., 203.));
    assert!(a.delete.is_none() && tmp.path().join("Pokus.mp4").exists());
    click(&mut a, pos2(436., 151.));
    click(&mut a, pos2(370., 203.));
    let now = Instant::now();
    while a.files.pending && now.elapsed() < Duration::from_secs(8) {
        std::thread::sleep(Duration::from_millis(20));
        a.events();
    }
    pointer_frame(&mut a, pos2(4., 4.), None);
    assert!(
        a.lib.is_empty() && !tmp.path().join("Pokus.mp4").exists(),
        "{}",
        a.notice
    );
}

#[test]
fn interactive_tools() {
    let mut a = mock();
    a.p.compact = true;
    a.page = "tool".into();
    a.p.en = true;
    a.items = catalog(true);
    let click = |a: &mut App, p| {
        for _ in 0..3 {
            pointer_frame(a, p, None);
        }
        pointer_frame(a, p, Some(true));
        pointer_frame(a, p, Some(false));
    };
    let idle = pos2(1., 1.);
    a.selected = 2;
    a.tool.sample(&a.a.ctx);
    click(&mut a, pos2(240., 133.));
    let shown = hover_texts(&mut a, idle, 3);
    assert!(
        shown.iter().any(|t| t.starts_with('#') && t != "#827DBE"),
        "{shown:?}"
    );
    click(&mut a, pos2(450., 24.));
    assert!(
        hover_texts(&mut a, idle, 3)
            .iter()
            .any(|t| t.contains("drop an image"))
    );
    a.selected = 63;
    click(&mut a, pos2(345., 61.));
    click(&mut a, pos2(217., 251.));
    assert!(hover_texts(&mut a, idle, 3).iter().any(|t| t == "Pause"));
    click(&mut a, pos2(395., 251.));
    assert!(hover_texts(&mut a, idle, 3).iter().any(|t| t == "Start"));
    a.selected = 8;
    a.tool = Default::default();
    click(&mut a, pos2(440., 149.));
    let _ = hover_texts(&mut a, idle, 3);
    let target = pointer_frame(&mut a, idle, None)
        .shapes
        .into_iter()
        .find_map(|s| match s.shape {
            Shape::Text(t) if t.galley.text() == "mkv" => Some(t.pos + t.galley.size() / 2.),
            _ => None,
        })
        .expect("format popup");
    assert!(target.y > 0. && target.y < 300., "{target:?}");
    click(&mut a, target);
    assert_eq!(a.p.options["mega"], "mkv");
}

#[test]
fn pixel_inspector_zoom_pan_and_step() {
    let mut a = mock();
    a.p.compact = true;
    a.page = "tool".into();
    a.selected = 2;
    a.tool.sample(&a.a.ctx);
    let ctx = a.a.ctx.clone();
    let zoom = pos2(450., 218.);
    for _ in 0..3 {
        pointer_frame(&mut a, zoom, None);
    }
    let (xy, scale, _) = a.tool.sample_point();
    pointer_frame(&mut a, zoom, Some(true));
    pointer_frame(&mut a, zoom, Some(false));
    assert!(a.tool.sample_point().1 > scale);
    let center = a.tool.sample_point().2;
    let start = pos2(230., 110.);
    pointer_frame(&mut a, start, None);
    pointer_frame(&mut a, start, Some(true));
    pointer_frame(&mut a, start + vec2(55., 20.), None);
    pointer_frame(&mut a, start + vec2(55., 20.), Some(false));
    assert!(a.tool.sample_point().2.x < center.x);
    assert_eq!(a.tool.sample_point().0, xy);
    let _ = ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(476., 300.))),
            events: vec![eframe::egui::Event::Key {
                key: Key::ArrowRight,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
            ..Default::default()
        },
        |ctx| a.draw(ctx),
    );
    assert_eq!(a.tool.sample_point().0, (xy.0 + 1, xy.1));
}

pub(super) fn raster(
    ctx: &Context,
    f: FullOutput,
    size: Vec2,
    tex: &mut HashMap<TextureId, ColorImage>,
) -> image::RgbImage {
    for (id, delta) in f.textures_delta.set {
        let c = match delta.image {
            ImageData::Color(c) => (*c).clone(),
            ImageData::Font(font) => ColorImage {
                size: font.size,
                pixels: font.srgba_pixels(None).collect(),
            },
        };
        if let Some([x, y]) = delta.pos {
            let base = tex.get_mut(&id).unwrap();
            for j in 0..c.height() {
                for i in 0..c.width() {
                    base[(x + i, y + j)] = c[(i, j)]
                }
            }
        } else {
            tex.insert(id, c);
        }
    }
    let mut img = image::RgbImage::new(size.x as _, size.y as _);
    for prim in ctx.tessellate(f.shapes, 1.) {
        let clip = prim.clip_rect;
        let eframe::egui::epaint::Primitive::Mesh(m) = prim.primitive else {
            continue;
        };
        let t = &tex[&m.texture_id];
        for tri in m.indices.chunks_exact(3) {
            let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| m.vertices[i as usize]);
            let r = Rect::from_two_pos(a.pos, b.pos)
                .union(Rect::from_min_max(c.pos, c.pos))
                .intersect(clip)
                .intersect(Rect::from_min_size(Pos2::ZERO, size));
            let u = b.pos - a.pos;
            let v = c.pos - a.pos;
            let det = u.x * v.y - u.y * v.x;
            if det.abs() < 0.0001 {
                continue;
            }
            for y in r.top() as u32..r.bottom().ceil() as u32 {
                for x in r.left() as u32..r.right().ceil() as u32 {
                    let d = pos2(x as f32 + 0.5, y as f32 + 0.5) - a.pos;
                    let j = (d.x * v.y - d.y * v.x) / det;
                    let k = (u.x * d.y - u.y * d.x) / det;
                    let i = 1. - j - k;
                    if i < 0. || j < 0. || k < 0. {
                        continue;
                    }
                    let uv = a.uv.to_vec2() * i + b.uv.to_vec2() * j + c.uv.to_vec2() * k;
                    let color = t[(
                        ((uv.x * t.width() as f32) as usize).min(t.width() - 1),
                        ((uv.y * t.height() as f32) as usize).min(t.height() - 1),
                    )];
                    let pixel = img.get_pixel_mut(x, y);
                    let blend = |l: usize| {
                        (a.color[l] as f32 * i + b.color[l] as f32 * j + c.color[l] as f32 * k)
                            * color[l] as f32
                            / 255.
                    };
                    for l in 0..3 {
                        pixel[l] = (blend(l) + pixel[l] as f32 * (1. - blend(3) / 255.)) as u8;
                    }
                }
            }
        }
    }

    img
}
#[test]
fn dismissing_a_notice_keeps_the_window_open() {
    for small in [true, false] {
        let mut a = mock();
        a.p.compact = small;
        a.page = "capture".into();
        a.success("Uloženo do knihovny");
        let shapes = pointer_frame(&mut a, pos2(1., 1.), None).shapes;
        let text = shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == "Uloženo do knihovny" => Some(t.pos),
                _ => None,
            })
            .expect("notice shown");
        let panel = shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Rect(r) if r.rect.contains(text) && r.rect.height() <= 40. => Some(r.rect),
                _ => None,
            })
            .last()
            .expect("notice panel");
        let x = panel.right_center() - vec2(18., 0.);
        for pressed in [None, Some(true), Some(false), None] {
            pointer_frame(&mut a, x, pressed);
        }
        assert!(a.files.feedback.is_none(), "{small}");
        assert!(!a.a.quit.load(SeqCst), "{small}");
    }
}

#[test]
fn picking_feedback_and_stop() {
    let mut a = mock();
    a.page = "tool".into();
    a.selected = 1;
    a.click_session.picking = true;
    for x in [-800, 705] {
        a.a.emit("click-point", (x, 130)).unwrap();
    }
    a.events();
    let idle = pos2(1., 1.);
    let text = hover_texts(&mut a, idle, 3);
    assert!(text.iter().any(|t| t.contains("2/100")));
    assert!(text.iter().any(|t| t.contains("-800")));
    a.a.emit("click-end", "").unwrap();
    a.events();
    assert!(!a.click_session.active());
    assert_eq!(a.p.plan.points.len(), 2);
    a.click_session.running = true;
    a.a.emit("click-count", 3).unwrap();
    a.events();
    assert!(
        hover_texts(&mut a, idle, 3)
            .iter()
            .any(|t| t.contains("3 s"))
    );
    a.a.emit("click-end", "").unwrap();
    a.events();
    assert_eq!(a.click_session.countdown, 0);
}

#[test]
fn compact_resize_keeps_window_visible() {
    let mut a = mock();
    let at = pos2(388., 18.);
    pointer_frame(&mut a, at, None);
    pointer_frame(&mut a, at, Some(true));
    let out = pointer_frame(&mut a, at, Some(false));
    let cmds = &out.viewport_output[&ViewportId::ROOT].commands;
    let visible = cmds
        .iter()
        .position(|c| matches!(c, ViewportCommand::Visible(true)))
        .unwrap();
    let resize = cmds
        .iter()
        .position(|c| matches!(c, ViewportCommand::Resizable(true)))
        .unwrap();
    assert!(visible < resize);
    assert!(!a.p.compact);
    assert!(a.animate.is_some());
}

#[test]
#[ignore = "Briefly shows an isolated native test window"]
fn native_tray_resize() {
    use winit::platform::windows::EventLoopBuilderExtWindows;
    struct Probe {
        app: App,
        phase: usize,
        started: Instant,
    }
    impl eframe::App for Probe {
        fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
            let h = self.app.a.hwnd as _;
            assert!(self.started.elapsed() < Duration::from_secs(8));
            if self.phase == 0 {
                unsafe {
                    ShowWindow(h, SW_SHOWNOACTIVATE);
                }
                self.phase = 1;
            } else if self.phase == 1 {
                self.app.toggle();
                self.phase = 2;
            } else if self.app.animate.is_none() {
                assert_ne!(unsafe { IsWindowVisible(h) }, 0, "phase {}", self.phase);
                let width = ctx.input(|i| i.screen_rect().width());
                if self.phase == 2 {
                    assert!((width - 980.).abs() < 2., "{width}");
                    self.app.toggle();
                    self.phase = 3;
                } else {
                    assert!((width - 476.).abs() < 2., "{width}");
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
            self.app.draw(ctx);
            ctx.request_repaint();
        }
    }
    let viewport = ViewportBuilder::default()
        .with_visible(false)
        .with_decorations(false)
        .with_resizable(false)
        .with_inner_size([476., 300.]);
    let opts = eframe::NativeOptions {
        viewport,
        event_loop_builder: Some(Box::new(|b| {
            b.with_any_thread(true);
        })),
        ..Default::default()
    };
    eframe::run_native(
        "QUANT resize check",
        opts,
        Box::new(|cc| {
            let mut app = mock();
            app.a.ctx = cc.egui_ctx.clone();
            app.icons = layout::theme(&app.a.ctx);
            let RawWindowHandle::Win32(h) = cc.window_handle().unwrap().as_raw() else {
                unreachable!()
            };
            app.a.hwnd = h.hwnd.get();
            Ok(Box::new(Probe {
                app,
                phase: 0,
                started: Instant::now(),
            }))
        }),
    )
    .unwrap();
}

#[test]
fn popup_fit_and_dismissal() {
    use eframe::egui::Event as E;
    for (small, size) in [
        (true, vec2(476., 300.)),
        (false, vec2(620., 340.)),
        (false, vec2(980., 660.)),
    ] {
        for kind in ["gradient", "format", "report"] {
            let mut a = mock();
            a.p.compact = small;
            a.p.en = true;
            a.items = catalog(true);
            a.page = if kind == "report" { "report" } else { "tool" }.into();
            a.selected = match kind {
                "gradient" => 7,
                "format" => 8,
                _ => 0,
            };
            let ctx = a.a.ctx.clone();
            let mut tex = HashMap::new();
            let path = std::env::var_os("QUANT_POPUP_RENDER");
            let mut frame = |app: &mut App, events: Vec<E>, save: bool| {
                let out = ctx.run(
                    RawInput {
                        events,
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                        predicted_dt: 0.1,
                        ..Default::default()
                    },
                    |ctx| app.draw(ctx),
                );
                if let Some(path) = &path {
                    let img = raster(&ctx, out.clone(), size, &mut tex);
                    if save {
                        img.save(Path::new(path).join(format!("{kind}-{}.png", size.x)))
                            .unwrap();
                    }
                }
                out
            };
            let _ = frame(&mut a, vec![], false);
            let f = frame(&mut a, vec![], false);
            let hit = f
                .shapes
                .iter()
                .find_map(|op| match &op.shape {
                    Shape::Rect(r)
                        if kind == "gradient" && r.fill == Color32::from_rgb(133, 188, 255) =>
                    {
                        Some(r.rect.center())
                    }
                    Shape::Text(t)
                        if (kind == "format" && t.galley.text() == "mp4")
                            || (kind == "report"
                                && t.galley.text() == a.items[0]["title"].as_str().unwrap()) =>
                    {
                        Some(t.pos + t.galley.size() / 2.)
                    }
                    _ => None,
                })
                .expect("picker trigger");
            let click = |at: Pos2, pressed| {
                vec![
                    E::PointerMoved(at),
                    E::PointerButton {
                        pos: at,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ]
            };
            frame(&mut a, vec![E::PointerMoved(hit)], false);
            frame(&mut a, click(hit, true), false);
            frame(&mut a, click(hit, false), false);
            for _ in 0..3 {
                frame(&mut a, vec![E::PointerMoved(pos2(2., 2.))], false);
            }
            let popup = frame(&mut a, vec![], true);
            assert!(
                ctx.memory(|m| m.any_popup_open()),
                "{kind} {size:?} {hit:?}"
            );
            let layer = ctx.memory(|m| m.top_modal_layer()).unwrap();
            let bounds = ctx.memory(|m| m.area_rect(layer.id)).unwrap();
            assert!(
                Rect::from_min_size(Pos2::ZERO, size)
                    .shrink(4.)
                    .contains_rect(bounds),
                "{kind} {size:?} {bounds:?}"
            );
            let target = match kind {
                "gradient" => "Apply",
                "format" => "ass",
                _ => "Auto clicker",
            };
            assert!(popup.shapes.iter().any(|op|matches!(&op.shape,Shape::Text(t) if t.galley.text()==target && op.clip_rect.contains_rect(Rect::from_min_size(t.pos,t.galley.size())))),"{kind} {size:?} {target}");
            let key = |key| E::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            };
            if kind == "format" {
                frame(&mut a, vec![E::Text("flac".into())], false);
                frame(&mut a, vec![key(Key::Enter)], false);
                assert_eq!(a.p.options["mega"], "flac");
            } else if kind == "gradient" {
                let pick = pos2(bounds.left() + 55., bounds.center().y);
                frame(&mut a, click(pick, true), false);
                frame(&mut a, click(pick, false), false);
                if small {
                    let apply = popup
                        .shapes
                        .iter()
                        .find_map(|op| match &op.shape {
                            Shape::Text(t) if t.galley.text() == "Apply" => {
                                Some(t.pos + t.galley.size() / 2.)
                            }
                            _ => None,
                        })
                        .unwrap();
                    frame(&mut a, click(apply, true), false);
                    frame(&mut a, click(apply, false), false);
                } else {
                    let outside = pos2(40., 55.);
                    frame(&mut a, click(outside, true), false);
                    frame(&mut a, click(outside, false), false);
                }
                let after = frame(&mut a, vec![], false);
                assert_eq!(a.page, "tool");
                assert_eq!(
                    after
                        .shapes
                        .iter()
                        .any(|op| matches!(&op.shape,Shape::Text(t) if t.galley.text()=="#85BCFF")),
                    !small
                );
            } else {
                let page = a.page.clone();
                frame(&mut a, vec![key(Key::Escape)], false);
                assert_eq!(a.page, page);
            }
            assert!(!ctx.memory(|m| m.any_popup_open()));
        }
    }
}

#[test]
fn activity_never_moves_the_brand() {
    for size in [vec2(476., 300.), vec2(580., 300.), vec2(980., 660.)] {
        let mut a = mock();
        a.p.compact = size.x < 580.;
        let ctx = a.a.ctx.clone();
        let mut original = None;
        for state in 0..3 {
            if state == 1 {
                a.a.hub.ready_for_preview();
            }
            if state == 2 {
                a.a.hub.recording_for_preview();
            }
            let frame = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                    ..Default::default()
                },
                |ctx| a.draw(ctx),
            );
            label_audit(&frame, "activity", state, size);
            let name = frame
                .shapes
                .iter()
                .find_map(|op| match &op.shape {
                    Shape::Text(line) if line.galley.text() == "QUANT" => Some(line.pos),
                    _ => None,
                })
                .unwrap();
            assert_eq!(name, *original.get_or_insert(name));
        }
    }
}

#[test]
fn shared_checkboxes_have_independent_click_targets() {
    use eframe::egui::Event;
    for small in [true, false] {
        let ctx = Context::default();
        let _icons = layout::theme(&ctx);
        let mut values = [false, true, false];
        let mut draw = |events: Vec<Event>| {
            let mut areas = [Rect::NOTHING; 3];
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        Pos2::ZERO,
                        if small {
                            vec2(476., 300.)
                        } else {
                            vec2(980., 660.)
                        },
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        areas[0] =
                            controls::checkbox(ui, &mut values[0], "Show subtitles over the game")
                                .rect;
                        for i in 1..3 {
                            let area = ui.allocate_space(vec2(26., 32.)).1;
                            areas[i] = controls::checkbox_at(ui, area, &mut values[i], "Rule").rect;
                        }
                    });
                },
            );
            (areas, values)
        };
        let (r, _) = draw(vec![]);
        let mut click = |pos: Pos2| {
            let press = |pressed| {
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ]
            };
            draw(press(true));
            draw(press(false)).1
        };
        assert_eq!(
            click(r[0].left_center() + vec2(69., 0.)),
            [true, true, false]
        );
        assert_eq!(click(r[1].center()), [true, false, false]);
        assert_eq!(click(r[2].center()), [true, false, true]);
        assert_eq!(
            click(r[0].left_center() + vec2(8., 0.)),
            [false, false, true]
        );
    }
}

#[test]
fn tour_navigation() {
    let mut a = mock();
    let ctx = a.a.ctx.clone();
    a.guide.start();
    a.p.toured = false;
    let mut frame = |key: Key| {
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(476., 300.))),
            ..Default::default()
        };
        for pressed in [true, false] {
            input.events.push(eframe::egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed,
                repeat: false,
                modifiers: Default::default(),
            });
        }
        let _ = ctx.run(input, |ctx| a.draw(ctx));
        a.guide.step
    };
    assert_eq!(frame(Key::ArrowRight), 1);
    assert_eq!(frame(Key::ArrowLeft), 0);
    for step in [1, 2, 3, 3] {
        assert_eq!(frame(Key::ArrowRight), step);
    }
    frame(Key::Escape);
    assert!(!a.guide.open && a.p.toured && a.page == "tools");
}

/// Moves between pages with animations on. The content must rise in, the menu
/// pill must travel and repaints must stop once everything has arrived.
#[test]
fn motion_settles() {
    let mut a = mock();
    let ctx = a.a.ctx.clone();
    a.p.compact = true;
    a.p.en = true;
    look::apply(&ctx, &a.p.look);
    let size = vec2(476., 300.);
    let folder = std::env::var("QUANT_TEST_MOTION").ok();
    let mut tex = HashMap::<TextureId, ColorImage>::new();
    let mut time = 0.;
    let mut frame = |a: &mut App, events: Vec<eframe::egui::Event>, name: &str| {
        time += 0.02;
        let out = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ctx| a.draw(ctx),
        );
        let again = out.viewport_output.values().any(|v| v.repaint_delay.is_zero());
        let img = raster(&ctx, out, size, &mut tex);
        if let Some(folder) = &folder {
            img.save(Path::new(folder).join(format!("{name}.png"))).unwrap();
        }
        (img, again)
    };
    for _ in 0..30 {
        frame(&mut a, vec![], "start");
    }
    a.go("settings");
    let mut moving = 0;
    let mut frames = vec![];
    for i in 0..30 {
        let (img, again) = frame(&mut a, vec![], &format!("page{i:02}"));
        moving += usize::from(again);
        frames.push(img);
    }
    assert!((5..=16).contains(&moving), "{moving}");
    assert!(frames[2] != frames[29] && frames[28] == frames[29]);
    // A press sinks the button and lets go again.
    let at = pos2(400., 22.);
    let button = |pressed| eframe::egui::Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    frame(&mut a, vec![eframe::egui::Event::PointerMoved(at)], "hover0");
    for i in 1..12 {
        frame(&mut a, vec![], &format!("hover{i}"));
    }
    frame(&mut a, vec![button(true)], "press0");
    for i in 1..12 {
        frame(&mut a, vec![], &format!("press{i}"));
    }
}
