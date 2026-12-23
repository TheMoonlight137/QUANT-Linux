use super::*;
use controls::{font, tabs};
use look::Order;
pub const BG: Color32 = Color32::from_rgb(11, 11, 14);
pub const PANEL: Color32 = Color32::from_rgb(19, 19, 22);
pub const FIELD: Color32 = Color32::from_rgb(25, 25, 29);
pub const LINE: Color32 = Color32::from_rgb(40, 40, 46);
pub const TEXT: Color32 = Color32::from_rgb(247, 247, 250);
pub const MUTED: Color32 = Color32::from_rgb(182, 182, 191);
pub const DEFAULT_ACCENT: Color32 = Color32::from_rgb(96, 229, 160);
pub const RED: Color32 = Color32::from_rgb(255, 116, 126);
/// Hyprland exposes no Wayland request to resize a stateful toplevel, so
/// QUANT sizes/moves its own floating window through the compositor IPC.
#[cfg(not(windows))]
fn hypr_dispatch(expr: &str) -> bool {
    std::process::Command::new("hyprctl")
        .args(["dispatch", expr])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}
#[cfg(not(windows))]
fn hypr_available() -> bool {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some()
        && std::process::Command::new("hyprctl")
            .arg("version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
}
#[cfg(not(windows))]
struct OwnWindow {
    address: String,
    at: [i32; 2],
    size: [i32; 2],
    floating: bool,
}
#[cfg(not(windows))]
fn own_hypr_window() -> Option<OwnWindow> {
    let pid = std::process::id();
    let out = std::process::Command::new("hyprctl")
        .args(["clients", "-j"])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let list = serde_json::from_slice::<Vec<serde_json::Value>>(&out.stdout).ok()?;
    let item = list
        .iter()
        .find(|c| {
            c["pid"].as_u64() == Some(pid as u64)
                && (c["title"].as_str() == Some("QUANT") || c["mapped"].as_bool() == Some(true))
        })?;
    let address = item["address"].as_str()?.to_owned();
    let at = [
        item["at"][0].as_i64()? as i32,
        item["at"][1].as_i64()? as i32,
    ];
    let size = [
        item["size"][0].as_i64()? as i32,
        item["size"][1].as_i64()? as i32,
    ];
    Some(OwnWindow {
        address,
        at,
        size,
        floating: item["floating"].as_bool().unwrap_or(false),
    })
}
#[cfg(not(windows))]
fn hypr_apply_geometry(size: Vec2, saved: Option<Pos2>) -> bool {
    let Some(win) = own_hypr_window() else { return false };
    let w = size.x.round().max(476.) as i32;
    let h = size.y.round().max(300.) as i32;
    let windows = super::monitors();
    let (cx, cy) = (win.at[0] + win.size[0] / 2, win.at[1] + win.size[1] / 2);
    // With no saved position, open on the primary monitor instead of whichever
    // output happened to be focused (e.g. a headless Sunshine output).
    let mon = if saved.is_none() {
        windows.first().copied()
    } else {
        windows
            .iter()
            .find(|r| cx >= r.left && cx < r.right && cy >= r.top && cy < r.bottom)
            .or_else(|| windows.first())
            .copied()
    }
    .unwrap_or(RECT { left: 0, top: 0, right: 1920, bottom: 1080 });
    let (mut x, mut y) = match saved {
        Some(p) => (p.x.round() as i32, p.y.round() as i32),
        // Center like the Windows window anchor does on first use.
        None => (
            mon.left + ((mon.right - mon.left - w) / 2).max(0),
            mon.top + ((mon.bottom - mon.top - h) / 2).max(0),
        ),
    };
    // Keep the whole window inside the monitor it is on.
    x = x.clamp(mon.left, (mon.right - w).max(mon.left));
    y = y.clamp(mon.top, (mon.bottom - h).max(mon.top));
    let a = &win.address;
    let win_arg = format!("window=\"address:{a}\"");
    let mut ok = true;
    if !win.floating {
        ok &= hypr_dispatch(&format!("hl.dsp.window.float({{action=\"set\",{win_arg}}})"));
    }
    ok &= hypr_dispatch(&format!(
        "hl.dsp.window.fullscreen({{mode=\"fullscreen\",action=\"unset\",{win_arg}}})"
    ));
    ok &= hypr_dispatch(&format!(
        "hl.dsp.window.fullscreen({{mode=\"maximized\",action=\"unset\",{win_arg}}})"
    ));
    ok &= hypr_dispatch(&format!(
        "hl.dsp.window.resize({{x={w},y={h},{win_arg}}})"
    ));
    ok &= hypr_dispatch(&format!(
        "hl.dsp.window.move({{x={x},y={y},{win_arg}}})"
    ));
    ok
}
#[cfg(not(windows))]
fn hypr_active_workspace_id() -> Option<String> {
    let out = std::process::Command::new("hyprctl")
        .args(["activeworkspace", "-j"])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    v["id"].as_i64().map(|id| id.to_string())
}
/// Hide QUANT on Hyprland by moving it to a private special workspace.
#[cfg(not(windows))]
pub(super) fn linux_hide_window() -> bool {
    if !hypr_available() {
        return false;
    }
    let Some(win) = own_hypr_window() else { return false };
    hypr_dispatch(&format!(
        "hl.dsp.window.move({{workspace=\"special:quant-minimized\",follow=false,window=\"address:{}\"}})",
        win.address
    ))
}
/// Restore QUANT from the special workspace to the active workspace.
#[cfg(not(windows))]
pub(super) fn linux_show_window() -> bool {
    if hypr_available() {
        let Some(win) = own_hypr_window() else { return false };
        let ws = hypr_active_workspace_id().unwrap_or_else(|| "e+0".into());
        let moved = hypr_dispatch(&format!(
            "hl.dsp.window.move({{workspace=\"{ws}\",follow=true,window=\"address:{}\"}})",
            win.address
        ));
        let _ = hypr_dispatch(&format!(
            "hl.dsp.focus({{window=\"address:{}\"}})",
            win.address
        ));
        return moved;
    }
    false
}
#[cfg(not(windows))]
fn hypr_toggle_maximized() -> bool {
    let Some(win) = own_hypr_window() else { return false };
    hypr_dispatch(&format!(
        "hl.dsp.window.fullscreen({{mode=\"maximized\",action=\"toggle\",window=\"address:{}\"}})",
        win.address
    ))
}

static ACCENT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(u32::MAX);
/// The accent colour. Green unless the user picked another one.
pub fn green() -> Color32 {
    let [r, g, b, a] = ACCENT.load(SeqCst).to_le_bytes();
    if a == 0 {
        Color32::from_rgb(r, g, b)
    } else {
        DEFAULT_ACCENT
    }
}
pub fn bright() -> Color32 {
    green().lerp_to_gamma(Color32::WHITE, 0.32)
}
pub fn set_accent(c: Option<[u8; 3]>) {
    ACCENT.store(
        c.map_or(u32::MAX, |[r, g, b]| u32::from_le_bytes([r, g, b, 0])),
        SeqCst,
    );
}
pub fn tr(en: bool, c: &'static str, e: &'static str) -> &'static str {
    if en { e } else { c }
}
pub fn theme(ctx: &Context) -> HashMap<String, TextureHandle> {
    let mut fonts = FontDefinitions::default();
    let mut style = Style::default();
    for (family, name, path) in [
        (FontFamily::Proportional, "regular", "segoeui.ttf"),
        (FontFamily::Name("bold".into()), "bold", "seguisb.ttf"),
        (
            FontFamily::Name("display".into()),
            "display",
            "segoeuib.ttf",
        ),
    ] {
        let data = fs::read(
            PathBuf::from(std::env::var_os("WINDIR").unwrap_or("C:/Windows".into()))
                .join("Fonts")
                .join(path),
        );
        let mut names = fonts.families[&FontFamily::Proportional].clone();
        if let Ok(bytes) = data {
            fonts.font_data.insert(
                name.into(),
                FontData::from_owned(bytes)
                    .tweak(eframe::egui::epaint::text::FontTweak {
                        scale: 1.04,
                        ..Default::default()
                    })
                    .into(),
            );
            names.insert(0, name.into());
        }
        fonts.families.insert(family, names);
    }
    // Linux has no Segoe UI. Add a font with arrow/symbol coverage as a
    // fallback so "YouTube → MP4" renders an arrow instead of a tofu box.
    #[cfg(not(windows))]
    {
        let paths = [
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/noto/NotoSansSymbols2-Regular.ttf",
        ];
        if let Some(bytes) = paths.iter().find_map(|p| fs::read(p).ok()) {
            fonts
                .font_data
                .insert("symbols".into(), FontData::from_owned(bytes).into());
            for family in [
                FontFamily::Proportional,
                FontFamily::Monospace,
                FontFamily::Name("bold".into()),
                FontFamily::Name("display".into()),
            ] {
                fonts
                    .families
                    .entry(family)
                    .or_default()
                    .push("symbols".into());
            }
        }
    }
    ctx.set_fonts(fonts);
    style.visuals = Visuals::dark();
    let v = &mut style.visuals;
    v.override_text_color = Some(TEXT);
    v.interact_cursor = Some(CursorIcon::PointingHand);
    style.interaction.tooltip_delay = 0.8;
    style.interaction.tooltip_grace_time = 0.;
    style.spacing.tooltip_width = 300.;
    v.window_fill = PANEL;
    v.panel_fill = BG;
    v.extreme_bg_color = FIELD;
    v.faint_bg_color = FIELD;
    v.selection.bg_fill = Color32::from_gray(72);
    v.selection.stroke = Stroke::new(1.0_f32, TEXT);
    v.widgets.inactive.weak_bg_fill = FIELD;
    v.widgets.inactive.bg_fill = FIELD;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, LINE);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(41, 41, 46);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(74, 74, 84));
    v.widgets.active.weak_bg_fill = Color32::from_rgb(51, 51, 59);
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(95, 95, 107));
    v.widgets.open.weak_bg_fill = Color32::from_rgb(37, 37, 43);
    v.widgets.open.bg_stroke = v.widgets.hovered.bg_stroke;
    style
        .text_styles
        .insert(TextStyle::Small, FontId::proportional(12.));

    for w in [
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
        &mut v.widgets.noninteractive,
    ] {
        w.corner_radius = CornerRadius::same(8);
        w.expansion = 0.;
    }
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(48, 48, 54));
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, LINE);
    v.hyperlink_color = TEXT;
    style.text_styles.insert(TextStyle::Button, font(13., true));
    style.text_styles.insert(TextStyle::Body, font(14., false));
    style.spacing.item_spacing = vec2(6., 7.);
    style.spacing.interact_size.y = 29.;
    style.spacing.button_padding = vec2(9., 4.);
    style.animation_time = 0.13;
    ctx.set_style(style);
    let mut raw: HashMap<String, String> =
        serde_json::from_str(include_str!("../ui/icons.json")).unwrap();
    raw.insert(
        "starred".into(),
        raw["favorites"].replace("<path ", r#"<path fill="currentColor" "#),
    );
    let mut icons = HashMap::new();
    for (id, parts) in raw {
        let xml = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" viewBox="0 0 24 24" fill="none" stroke="#fff" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round">{}</svg>"##,
            parts.replace("currentColor", "#fff")
        );
        let tree = resvg::usvg::Tree::from_str(&xml, &Default::default()).unwrap();
        let mut map = resvg::tiny_skia::Pixmap::new(48, 48).unwrap();
        resvg::render(&tree, Default::default(), &mut map.as_mut());
        icons.insert(
            id.clone(),
            ctx.load_texture(
                id,
                ColorImage::from_rgba_premultiplied([48, 48], map.data()),
                Default::default(),
            ),
        );
    }
    let logo = logo();
    icons.insert(
        "brand".into(),
        ctx.load_texture(
            "brand",
            ColorImage::from_rgba_unmultiplied([logo.width as _, logo.height as _], &logo.rgba),
            Default::default(),
        ),
    );
    icons
}
fn text(p: &Painter, pos: Pos2, s: &str, size: f32, c: Color32, bold: bool) {
    p.text(
        pos,
        Align2::LEFT_CENTER,
        s,
        FontId::new(
            size,
            if bold && size >= 15.5 {
                FontFamily::Name("display".into())
            } else if bold {
                FontFamily::Name("bold".into())
            } else {
                FontFamily::Proportional
            },
        ),
        c,
    );
}
fn fade(ui: &Ui, r: Rect, c: Color32, rs: &Response, rad: u8) -> f32 {
    let amt = ui.ctx().animate_bool(rs.id, rs.hovered());
    ui.painter()
        .rect_filled(r, rad, c.lerp_to_gamma(Color32::from_rgb(33, 33, 38), amt));
    amt
}
pub fn primary(ui: &mut Ui, label: &str) -> bool {
    action_cell(ui, label, true)
}
pub fn action_cell(ui: &mut Ui, label: &str, primary: bool) -> bool {
    let r = ui
        .allocate_space(vec2(
            ui.available_width(),
            if controls::compact(ui) { 34. } else { 44. },
        ))
        .1;
    controls::button(ui, r, label, primary, primary).clicked()
}
pub fn field(ui: &mut Ui, name: &str, s: &mut String) {
    ui.label(name);
    ui.add(
        TextEdit::singleline(s)
            .margin(Margin::symmetric(8, 6))
            .desired_width(f32::INFINITY),
    );
}
pub fn choose(ui: &mut Ui, id: &str, label: &str, v: &mut String, choices: &[(String, String)]) {
    if choices.is_empty() {
        return;
    }
    if !label.is_empty() {
        ui.label(
            RichText::new(label).font(font(if controls::compact(ui) { 13. } else { 14. }, true)),
        );
    }
    if choices.len() <= 5
        && choices.iter().all(|(_, name)| {
            ui.painter()
                .layout_no_wrap(
                    name.clone(),
                    font(if controls::compact(ui) { 12. } else { 13. }, true),
                    TEXT,
                )
                .size()
                .x
                + 24.
                < ui.available_width() / choices.len() as f32
        })
    {
        let mut current = choices.iter().position(|(key, _)| key == v).unwrap_or(0);
        let r = ui
            .allocate_space(vec2(
                ui.available_width(),
                if controls::compact(ui) { 31. } else { 40. },
            ))
            .1;
        let w = (r.width() + 6.) / choices.len() as f32;
        for (i, (_, label)) in choices.iter().enumerate() {
            let b = Rect::from_min_size(r.min + vec2(i as f32 * w, 0.), vec2(w - 6., r.height()));
            let active = current == i;
            if controls::choice(ui, b, label, active).clicked() {
                current = i;
                *v = choices[i].0.clone()
            }
        }
    } else {
        let r = ui
            .allocate_space(vec2(
                ui.available_width(),
                if controls::compact(ui) { 31. } else { 38. },
            ))
            .1;
        controls::combo(ui, r, id, label, v, choices);
    }
}
fn search_id() -> Id {
    Id::new("tool-search")
}
pub(super) fn fold(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' => 'a',
            'č' => 'c',
            'ď' => 'd',
            'é' | 'ě' => 'e',
            'í' => 'i',
            'ň' => 'n',
            'ó' => 'o',
            'ř' => 'r',
            'š' => 's',
            'ť' => 't',
            'ú' | 'ů' => 'u',
            'ý' => 'y',
            'ž' => 'z',
            _ => c,
        })
        .collect()
}
pub(super) fn matches_query(t: &V, q: &str) -> bool {
    if q.trim().is_empty() {
        return true;
    }
    let text = fold(&format!("{} {} {}", t["title"], t["tags"], t["sub"]));
    q.split_whitespace().all(|word| text.contains(word))
}
// Keep the scrollbar in the window gutter, outside the clickable cards and stars.
fn scroll(ui: &mut Ui, key: impl std::hash::Hash, reset: bool, draw: impl FnOnce(&mut Ui)) {
    // A new page rises into place. The header and the menu stay still.
    let shown = controls::enter(ui.ctx(), Id::new("page"), Id::new(&key).value());
    let mut region = ui.available_rect_before_wrap();
    region.min.y += (10. * (1. - shown)).round();
    let full = region.with_max_x(ui.ctx().input(|i| i.screen_rect().right()) - 3.);
    let mut surface = ui.new_child(UiBuilder::new().max_rect(full));
    let theme = ui.style().clone();
    let colors = &mut surface.visuals_mut().widgets;
    colors.inactive.bg_fill = Color32::from_rgb(64, 64, 71);
    colors.hovered.bg_fill = Color32::from_rgb(91, 91, 101);
    colors.active.bg_fill = Color32::from_rgb(122, 122, 133);
    let bar = &mut surface.spacing_mut().scroll;
    bar.floating = true;
    bar.floating_allocated_width = 0.;
    bar.bar_width = 7.;
    bar.floating_width = 5.;
    bar.bar_outer_margin = 0.;
    bar.handle_min_length = 25.;
    bar.foreground_color = false;
    bar.dormant_background_opacity = 0.;
    bar.active_background_opacity = 0.;
    bar.interact_background_opacity = 0.;
    bar.dormant_handle_opacity = 1.;
    bar.active_handle_opacity = 1.;
    bar.interact_handle_opacity = 1.;
    let mut scroller = ScrollArea::vertical()
        .id_salt(key)
        .auto_shrink([false, false]);
    if reset {
        scroller = scroller.vertical_scroll_offset(0.);
    }
    scroller.show(&mut surface, |content| {
        content.set_style(theme);
        content.multiply_opacity(0.25 + 0.75 * shown);
        content.set_max_width(region.width());
        content.set_clip_rect(content.clip_rect().intersect(region.expand2(vec2(1., 0.))));
        draw(content)
    });
}
impl App {
    pub(super) fn open_tool(&mut self, i: usize) {
        if let Some(key) = self.items[i]["id"].as_str().and_then(quant::engine::linux_unavailable) {
            let en = self.p.en;
            self.notice = tr(
                en,
                match key {
                    "limiter" => "Limiter vyžaduje Windows WinDivert.",
                    "uninstall" => "Odinstalace používá registry Windows.",
                    "restore" => "Obnova vyžaduje Windows File Recovery.",
                    _ => "Barvy monitoru nejsou ve Waylandu dostupné.",
                },
                match key {
                    "limiter" => "Limiter requires Windows WinDivert.",
                    "uninstall" => "Uninstaller uses the Windows registry.",
                    "restore" => "Recovery requires Windows File Recovery.",
                    _ => "Monitor colour is not available on Wayland.",
                },
            )
            .into();
            return;
        }
        let capture = self.items[i]["id"] == "capture";
        let clips = self.items[i]["id"] == "clipping";
        self.selected = i;
        if let Some(id) = self.items[i]["id"].as_str() {
            let uses = self.p.look.uses.entry(id.into()).or_default();
            *uses = uses.saturating_add(1);
        }
        self.tool = Default::default();
        self.click_session.confirm_clear = false;
        self.display.confirm_reset();
        self.paths.clear();
        self.go(if capture {
            "capture"
        } else if clips {
            "clipping"
        } else {
            "tool"
        });
    }

    pub fn toggle(&mut self) {
        let ctx = &self.a.ctx;
        let r = ctx.input(|i| i.screen_rect());
        if self.animate.is_some() {
            return;
        }
        // Native SW_RESTORE after a tray launch does not update winit's
        // VISIBLE flag. Resizable reapplies it, hiding the restored window.
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
        }
        self.p.compact = !self.p.compact;
        let size = if self.p.compact {
            vec2(476., 300.)
        } else {
            Vec2::from(self.p.size).max(vec2(580., 340.))
        };
        let saved = self.p.positions[self.p.compact as usize].map(Pos2::from);
        #[cfg(not(windows))]
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            if hypr_available() {
                // Compositor-driven resize; winit request_inner_size is ignored
                // for stateful Wayland toplevels and leaks the old max-size hint.
                let _ = hypr_apply_geometry(size, saved);
            } else {
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
            }
            self.animate = None;
            ctx.request_repaint();
            return;
        }
        #[cfg(not(windows))]
        let _ = r;
        ctx.send_viewport_cmd(ViewportCommand::Resizable(true));
        self.animate = Some((Instant::now(), r.size(), size));
        if let Some(at) = self.window_anchor(saved, size) {
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(at))
        }
        ctx.request_repaint();
    }
    fn window_anchor(&self, saved: Option<Pos2>, size: Vec2) -> Option<Pos2> {
        #[cfg(windows)]
        {
            use windows_sys::Win32::Graphics::Gdi::*;
            let h = self.a.hwnd as _;
            if self.a.hwnd == 0 {
                return saved;
            }
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as _,
                ..Default::default()
            };
            if unsafe { GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut info) }
                == 0
            {
                return saved;
            }
            let work = info.rcWork;
            let scale = self.a.ctx.pixels_per_point();
            let min = pos2(work.left as f32 / scale, work.top as f32 / scale);
            let max = pos2(work.right as f32 / scale, work.bottom as f32 / scale);
            let bounds = Rect::from_min_max(min, max);
            let center = self
                .a
                .ctx
                .input(|i| i.viewport().outer_rect.map(|r| r.center()))
                .unwrap_or(bounds.center());
            let target = saved
                .filter(|p| bounds.contains(*p))
                .unwrap_or(center - size / 2.);
            Some(pos2(
                target.x.clamp(min.x, (max.x - size.x).max(min.x)),
                target.y.clamp(min.y, (max.y - size.y).max(min.y)),
            ))
        }
        #[cfg(not(windows))]
        {
            // Clamp the restored position into one of the connected monitors.
            // Wayland compositors may still place the first window themselves.
            let scale = self.a.ctx.pixels_per_point();
            let ms = super::monitors();
            let bounds = ms.iter().find(|r| {
                saved.is_some_and(|p| {
                    p.x >= r.left as f32 / scale
                        && p.y >= r.top as f32 / scale
                        && p.x < r.right as f32 / scale
                        && p.y < r.bottom as f32 / scale
                })
            });
            let Some(r) = bounds else { return saved };
            let min = pos2(r.left as f32 / scale, r.top as f32 / scale);
            let max = pos2(r.right as f32 / scale, r.bottom as f32 / scale);
            let center = self
                .a
                .ctx
                .input(|i| i.viewport().outer_rect.map(|r| r.center()))
                .unwrap_or(min + (max - min) / 2.);
            let target = saved
                .filter(|p| p.x >= min.x && p.y >= min.y && p.x < max.x && p.y < max.y)
                .unwrap_or(center - size / 2.);
            Some(pos2(
                target.x.clamp(min.x, (max.x - size.x).max(min.x)),
                target.y.clamp(min.y, (max.y - size.y).max(min.y)),
            ))
        }
    }
    pub fn go(&mut self, id: &str) {
        self.limiter.leave();
        self.voice.stop();
        self.connect.stop();
        if self.suite.portal.sharing() {
            self.suite.portal.stop();
        }
        self.storage.leave();
        self.vision = Default::default();
        self.sorter.leave();
        self.phone.leave();
        self.mixer.stop_listening();
        self.cancel_file_edit();
        self.files.feedback = None;
        self.preview = None;
        self.cancel_bind();
        if id == "library" {
            self.library_load()
        }
        if id == "settings" {
            self.record.keys_page = false;
            self.record.status_page = false;
            self.record.look_page = false;
        }
        if matches!(id, "capture" | "clipping") {
            self.record.tab = 0;
            self.sources()
        }
        self.page = id.into();
        self.notice.clear();
        self.search.clear();
        self.searching = false;
    }
    pub fn icon(&self, p: &Painter, key: &str, pos: Pos2, d: f32, c: Color32) {
        if let Some(t) = self.icons.get(key) {
            p.image(
                t.id(),
                Rect::from_center_size(pos, Vec2::splat(d)),
                Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                c,
            );
        }
    }
    pub fn brand_label(&self, p: &Painter, c: Pos2, small: bool, narrow: bool) {
        self.icon(p, "brand", c, if small { 21. } else { 27. }, TEXT);
        text(
            p,
            c + vec2(if small { 19. } else { 23. }, 0.),
            "QUANT",
            if small {
                16.
            } else if narrow {
                18.
            } else {
                21.
            },
            TEXT,
            true,
        );
    }
    fn nav(&mut self, ui: &mut Ui) {
        let small = self.p.compact || controls::compact(ui);
        let en = self.p.en;
        let r = ui.max_rect();
        let hh = if small {
            45.
        } else if r.width() < 150. {
            59.
        } else if r.width() < 180. {
            70.
        } else {
            86.
        };
        let ox = if small || r.width() < 150. { 7. } else { 13. };
        let state = self.a.hub.view();
        let active = state.recording || state.replay || state.saving > 0;
        // Reserve a separate activity row above Settings, even at minimum window height.
        let bottom = r.bottom() - if small { 6. } else { 10. };
        let rows = if state.recording { 8. } else { 7. };
        let badge_height = if small { 25. } else { 31. };
        let reserve = if active { badge_height + 10. } else { 0. };
        let pitch = if small {
            30.0_f32
        } else {
            45.0_f32.min((r.height() - hh - 12.) / 8.)
        };
        let h = pitch.min((bottom - r.top() - hh - reserve) / rows);
        let brand = Rect::from_min_size(r.min, vec2(r.width(), hh));
        let mid = brand.center().y;
        let grab = ui.interact(brand, ui.id().with("brand"), Sense::drag());
        if grab.drag_started() {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag)
        }
        self.brand_label(
            ui.painter(),
            pos2(ox + if small { 19. } else { 25. }, mid),
            small,
            r.width() < 150.,
        );
        let recording = state.recording;
        // Filled in once the active row is known, so it stays behind the labels.
        let pill = ui.painter().add(Shape::Noop);
        if active {
            let label = if recording {
                format!("REC  {}", overlay::elapsed(state.elapsed))
            } else if state.saving > 0 {
                tr(en, "Ukládám…", "Saving…").into()
            } else if state.sleeping {
                tr(en, "Klipy · čekám", "Clips · idle").into()
            } else if !state.ready {
                tr(en, "Klipy · start", "Clips · starting").into()
            } else {
                format!(
                    "{}  ·  {} s",
                    tr(en, "Klipy", "Clips"),
                    self.p.record.seconds
                )
            };
            let rect = Rect::from_min_size(
                pos2(r.left() + ox, bottom - 3. * h - badge_height - 5.),
                vec2(r.width() - 2. * ox, badge_height),
            );
            let status = ui
                .interact(rect, ui.id().with("status"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let accent = if recording { RED } else { green() };
            let tint = if status.hovered() { 0.18 } else { 0.09 };
            ui.painter()
                .rect_filled(rect, 7, BG.lerp_to_gamma(accent, tint));
            ui.painter().circle_filled(
                rect.left_center() + vec2(if small { 12. } else { 15. }, 0.),
                3.,
                accent,
            );
            let line = controls::single_line(
                ui,
                &label,
                controls::font(if small { 11.5 } else { 13. }, true),
                accent,
                rect.width() - 27.,
            );
            ui.painter().galley(
                rect.center() + vec2(6., 0.) - line.size() * 0.5,
                line,
                accent,
            );
            controls::tooltip(&status, tr(en, "Aktivita", "Activity"));
            if status.clicked() {
                self.go("settings");
                self.record.status_page = true;
            }
            ui.ctx().request_repaint_after(Duration::from_millis(900));
        }
        for (i, (id, cs, eng)) in [
            ("tools", "Nástroje", "Tools"),
            ("favorites", "Oblíbené", "Favorites"),
            ("capture", "Záznam", "Record"),
            ("library", "Knihovna", "Library"),
            ("folder", "Výsledky", "Output"),
            ("settings", "Nastavení", "Settings"),
            ("report", "Nahlásit", "Report"),
            ("language", "Čeština", "English"),
        ]
        .into_iter()
        .enumerate()
        {
            if id == "capture" && !recording {
                continue;
            }
            let y = if i < 5 {
                brand.bottom() + h * (if !recording && i > 2 { i - 1 } else { i }) as f32
            } else {
                bottom - h * (8 - i) as f32
            };
            let rect = Rect::from_min_size(
                pos2(ox, y),
                vec2(r.width() - ox * 2., h - if small { 1. } else { 5. }),
            );
            let res = ui
                .interact(rect, ui.id().with(id), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let on = self.page == id
                || (id == "tools"
                    && (matches!(self.page.as_str(), "tool" | "clipping")
                        || (self.page == "capture" && !recording)));
            let mut color = Color32::from_rgb(205, 205, 214);
            if on {
                // A resized or rearranged menu moves the pill without a slide.
                let key = (small, recording, r.height() as i32);
                let y = controls::glide(ui.ctx(), ui.id().with(("pill", key)), rect.top());
                let away = ((y - rect.top()).abs() / rect.height()).min(1.);
                color = BG.lerp_to_gamma(color, away);
                ui.painter().set(
                    pill,
                    Shape::rect_filled(
                        Rect::from_min_size(pos2(rect.left(), y), rect.size()),
                        if small { 6 } else { 9 },
                        TEXT,
                    ),
                );
            } else {
                fade(
                    ui,
                    rect,
                    Color32::from_rgb(16, 16, 19),
                    &res,
                    if small { 6 } else { 9 },
                );
            }
            let py = rect.center().y;
            let center = pos2(ox + if small { 16. } else { 23. }, py);
            self.icon(
                ui.painter(),
                id,
                center,
                if small { 15. } else { 18. },
                if id == "capture" && !on { RED } else { color },
            );
            let x = ox
                + if small {
                    32.
                } else if r.width() < 150. {
                    39.
                } else {
                    44.
                };
            let label = tr(en, cs, eng);
            let galley = controls::single_line(
                ui,
                label,
                controls::font(if small || r.width() < 150. { 12.7 } else { 14. }, on),
                color,
                rect.right() - x - 3.,
            );
            ui.painter()
                .galley(pos2(x, py - galley.size().y * 0.5), galley, color);
            if res.clicked() {
                match id {
                    "folder" => self.open_output(),
                    "language" => {
                        self.p.en = !en;
                        self.items = catalog(!en);
                    }
                    _ => self.go(id),
                }
            }
        }
    }
    fn header(&mut self, ui: &mut Ui, r: Rect) {
        let en = self.p.en;
        let head = match self.page.as_str() {
            "tools" => tr(en, "Nástroje", "Tools"),
            "favorites" => tr(en, "Oblíbené", "Favorites"),
            "settings" => tr(en, "Nastavení", "Settings"),
            "report" => tr(en, "Nahlásit chybu", "Report issue"),
            "library" => tr(en, "Knihovna", "Library"),
            "capture" => tr(en, "Nahrávání", "Recording"),
            "clipping" => tr(en, "Klipování", "Clipping"),
            _ => self.items[self.selected]["title"].as_str().unwrap(),
        }
        .to_owned();
        let ww = ui.ctx().input(|i| i.screen_rect().width());
        let small = self.p.compact || ww < 580.;
        let mut left = r.left();
        let mut right = ww
            - if small {
                8.
            } else if ww < 760. {
                9.
            } else {
                16.
            };
        let cy = r.center().y;
        let radius = if small { 7 } else { 9 };
        let h = if small { 27. } else { 32. };
        let gap = if small { 2. } else { 3. };
        if !matches!(self.page.as_str(), "tools" | "favorites") {
            let b = Rect::from_center_size(pos2(left + 8., cy), vec2(h, h));
            let res = ui
                .interact(b, ui.id().with("back"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            fade(ui, b, BG, &res, radius);
            self.icon(
                ui.painter(),
                "back",
                b.center(),
                if small { 15. } else { 18. },
                MUTED,
            );
            if res.clicked() {
                self.go("tools")
            }
            left += if small { 25. } else { 31. };
        }
        let search_open = self.searching;
        for k in ["hide", "maximize", "minimize", "mode", "glass"] {
            if small && matches!(k, "maximize" | "minimize") {
                continue;
            }
            let mode = k == "mode";
            let glass = k == "glass";
            let show_mode = mode && (!small || !search_open);
            let show_search = glass && !small && !search_open && ww > 850.;
            let w = if show_mode {
                if small {
                    if en { 77. } else { 96. }
                } else if ww < 760. {
                    93.
                } else {
                    104.
                }
            } else if show_search {
                if ww > 920. { 120. } else { 83. }
            } else if mode {
                33.
            } else if glass && !small {
                37.
            } else {
                h
            };
            if !small && (glass || mode) {
                right -= 5.
            }
            let rect = Rect::from_center_size(pos2(right - w * 0.5, cy), vec2(w, h));
            right -= w + gap;
            let resp = ui
                .interact(rect, ui.id().with(("titlebar", k)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let framed = mode || glass && !small;
            let base = if framed {
                Color32::from_rgb(21, 21, 25)
            } else {
                BG
            };
            let over = if k == "hide" {
                Color32::from_rgb(183, 34, 52)
            } else if framed {
                Color32::from_rgb(35, 35, 41)
            } else {
                Color32::from_rgb(41, 41, 47)
            };
            let hover = ui
                .ctx()
                .animate_bool(resp.id.with("hover"), resp.hovered());
            let fg = if framed {
                Color32::from_rgb(212, 212, 219)
            } else {
                Color32::from_rgb(183, 183, 193)
            }
            .lerp_to_gamma(Color32::WHITE, hover);
            ui.painter()
                .rect_filled(rect, radius, base.lerp_to_gamma(over, hover));
            if framed {
                ui.painter().rect_stroke(
                    rect,
                    radius,
                    Stroke::new(
                        1.0_f32,
                        Color32::from_rgb(48, 48, 54)
                            .lerp_to_gamma(Color32::from_rgb(70, 70, 77), hover),
                    ),
                    StrokeKind::Inside,
                );
            }
            let icon = if mode {
                if self.p.compact { "expand" } else { "compact" }
            } else if k == "maximize" && ui.input(|i| i.viewport().maximized.unwrap_or(false)) {
                "restore"
            } else {
                k
            };
            let origin = if show_search || show_mode {
                rect.left_center() + vec2(if small { 15. } else { 18. }, 0.)
            } else {
                rect.center()
            };
            self.icon(
                ui.painter(),
                icon,
                origin,
                if small && k == "hide" { 19. } else { 15. },
                fg,
            );
            if show_mode {
                text(
                    ui.painter(),
                    rect.left_center() + vec2(if small { 28. } else { 32. }, 0.),
                    if self.p.compact {
                        tr(en, "Velké okno", "Expand")
                    } else {
                        tr(en, "Malé menu", "Compact")
                    },
                    12.,
                    fg,
                    false,
                );
            } else if show_search {
                text(
                    ui.painter(),
                    rect.left_center() + vec2(32., 0.),
                    tr(en, "Hledat", "Search"),
                    12.,
                    fg,
                    false,
                );
                if ww > 920. {
                    text(
                        ui.painter(),
                        rect.right_center() - vec2(41., 0.),
                        "Ctrl K",
                        12.,
                        Color32::from_rgb(158, 158, 170),
                        false,
                    );
                }
            }
            if resp.clicked() {
                match k {
                    "hide" => {
                        self.voice.stop();
                        self.connect.stop();
                        self.vision.pause();
                        self.mixer.stop_listening();
                        self.phone.stop();
                        #[cfg(windows)]
                        let to_tray = self.tray.is_some() && !self.a.quit.load(SeqCst);
                        // On Linux the close button quits: a StatusNotifier tray
                        // icon may not be visible in every desktop/bar.
                        #[cfg(not(windows))]
                        let to_tray = false;
                        if to_tray {
                            self.preview = None;
                            self.cancel_bind();
                            self.a.visible(false)
                        } else {
                            self.a.quit.store(true, SeqCst);
                            ui.ctx().send_viewport_cmd(ViewportCommand::Close)
                        }
                    }
                    "minimize" => {
                        self.mixer.stop_listening();
                        self.phone.leave();
                        #[cfg(not(windows))]
                        let hypr = if hypr_available() {
                            self.a.visible(false);
                            true
                        } else {
                            false
                        };
                        #[cfg(windows)]
                        let hypr = false;
                        if !hypr {
                            ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true))
                        }
                    }
                    "maximize" => {
                        #[cfg(not(windows))]
                        let hypr = if hypr_available() {
                            hypr_toggle_maximized()
                        } else {
                            false
                        };
                        #[cfg(windows)]
                        let hypr = false;
                        if !hypr {
                            ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(
                                !ui.input(|i| i.viewport().maximized.unwrap_or(false)),
                            ))
                        }
                    }
                    "mode" => self.toggle(),
                    _ => {
                        self.go("tools");
                        self.searching = !search_open;
                        if self.searching {
                            ui.memory_mut(|m| m.request_focus(search_id()));
                        }
                        ui.ctx().request_repaint();
                    }
                }
            }
        }
        let title = Rect::from_min_max(
            pos2(left, r.top()),
            pos2((right - 6.).max(left + 20.), r.bottom()),
        );
        if self.searching {
            // The input owns its own layout. The parent always reserves the full header height.
            let field = Rect::from_center_size(title.center(), vec2(title.width(), 32.));
            let id = search_id();
            let clear =
                Rect::from_center_size(field.right_center() - vec2(17., 0.), Vec2::splat(22.));
            let filled = !self.search.is_empty();
            let focused = ui.memory(|m| m.has_focus(id));
            ui.painter().rect(
                field,
                radius,
                FIELD,
                Stroke::new(
                    if focused { 1.6_f32 } else { 1.0_f32 },
                    if focused {
                        Color32::from_gray(215)
                    } else {
                        Color32::from_rgb(65, 65, 73)
                    },
                ),
                StrokeKind::Inside,
            );
            let edit_rect = Rect::from_min_max(
                field.min + vec2(11., 2.),
                field.max - vec2(if filled { 32. } else { 10. }, 2.),
            );
            let mut input = ui.new_child(
                UiBuilder::new()
                    .max_rect(edit_rect)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            input.set_clip_rect(edit_rect.intersect(ui.clip_rect()));
            input.visuals_mut().override_text_color = None;
            let was_enter = focused && ui.input(|i| i.key_pressed(Key::Enter));
            let edit = TextEdit::singleline(&mut self.search)
                .id(id)
                .frame(false)
                .margin(Margin::ZERO)
                .text_color(TEXT)
                .font(font(if small { 13. } else { 14. }, false))
                .hint_text(
                    RichText::new(tr(en, "Hledat nástroj…", "Search tools…"))
                        .color(Color32::from_rgb(137, 137, 148)),
                )
                .desired_width(edit_rect.width())
                .show(&mut input);
            if filled == self.search.is_empty() {
                ui.ctx().request_repaint()
            }
            if !self.search.is_empty() {
                let b = ui
                    .interact(clear, id.with("clear"), Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand);
                if b.hovered() {
                    ui.painter().rect_filled(clear, 6, Color32::from_gray(53));
                }
                self.icon(ui.painter(), "hide", clear.center(), 15., TEXT);
                if b.clicked() {
                    self.search.clear();
                    edit.response.request_focus()
                }
            }
            if was_enter {
                let q = fold(&self.search);
                if let Some(i) = self.items.iter().position(|t| matches_query(t, &q)) {
                    self.open_tool(i)
                } else {
                    edit.response.request_focus()
                }
            }
        } else {
            let nominal = if small { 16. } else { 23. };
            let family = |sz| {
                if sz >= 15.5 {
                    FontId::new(sz, FontFamily::Name("display".into()))
                } else {
                    font(sz, true)
                }
            };
            let tw = ui
                .painter()
                .layout_no_wrap(head.clone(), family(nominal), TEXT)
                .size()
                .x;
            let fit = (nominal * title.width() / tw.max(1.)).clamp(12., nominal);
            let line = controls::single_line(ui, &head, family(fit), TEXT, title.width());
            let grab = ui.interact(title, ui.id().with("drag"), Sense::drag());
            let pos = title.left_center() - vec2(0., line.size().y * 0.5);
            if line.elided
                && grab
                    .ctx
                    .pointer_hover_pos()
                    .is_some_and(|p| Rect::from_min_size(pos, line.size()).contains(p))
            {
                controls::tooltip(&grab, &head);
            }
            ui.painter().galley(pos, line, TEXT);
            if grab.drag_started() {
                ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag)
            }
        }
    }
    fn platforms(&mut self, ui: &mut Ui, groups: &[(&str, &str)], small: bool) {
        if self.p.group >= groups.len() {
            self.p.group = 0;
        }
        let en = self.p.en;
        let gap = if small { 5. } else { 10. };
        let w = (ui.available_width() - 3. * gap) / 4.;
        let h = if small {
            43.
        } else if w < 140. {
            58.
        } else {
            68.
        };
        let headings = !small && ui.available_height() > 385.;
        if headings {
            ui.label(
                RichText::new(tr(en, "Vyber službu", "Choose a platform")).font(font(16., true)),
            );
        }
        let area = ui
            .allocate_space(vec2(ui.available_width(), h * 2. + gap))
            .1;
        for (i, &(key, name)) in groups.iter().enumerate() {
            let rect = Rect::from_min_size(
                area.min + vec2((i % 4) as f32 * (w + gap), (i / 4) as f32 * (h + gap)),
                vec2(w, h),
            );
            let tint = match key {
                "yt" => Color32::from_rgb(255, 97, 103),
                "tiktok" => Color32::from_rgb(88, 230, 226),
                "twitch" => Color32::from_rgb(179, 135, 255),
                "kick" => Color32::from_rgb(111, 231, 76),
                "instagram" => Color32::from_rgb(255, 129, 178),
                "streamable" => Color32::from_rgb(73, 201, 245),
                "dailymotion" => Color32::from_rgb(122, 164, 255),
                _ => TEXT,
            };
            let resp = ui
                .interact(rect, ui.id().with(("platform", key)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            if resp.clicked() {
                self.p.group = i;
            }
            let active = self.p.group == i;
            resp.widget_info(|| {
                WidgetInfo::selected(WidgetType::SelectableLabel, true, active, name)
            });
            let hover = resp.hovered() || resp.has_focus();
            let bg = PANEL.lerp_to_gamma(
                tint,
                if active {
                    0.14
                } else if hover {
                    0.08
                } else {
                    0.
                },
            );
            let border = if active {
                tint
            } else if hover {
                LINE.lerp_to_gamma(tint, 0.5)
            } else {
                LINE
            };
            let p = ui.painter();
            p.rect(
                rect,
                if small { 7 } else { 11 },
                bg,
                Stroke::new(1_f32, border),
                StrokeKind::Inside,
            );
            let center = rect.center();
            let size = if small { 17. } else { 24. };
            self.icon(
                p,
                &format!("{key}video"),
                center - vec2(0., if small { 8. } else { 11. }),
                size,
                tint,
            );
            p.text(
                center + vec2(0., if small { 10. } else { 14. }),
                Align2::CENTER_CENTER,
                name,
                font(
                    if small {
                        11.
                    } else if w < 140. {
                        13.
                    } else {
                        14.
                    },
                    true,
                ),
                if active { tint } else { TEXT },
            );
        }
        ui.add_space(if small { 5. } else { 10. });
        if headings {
            ui.label(
                RichText::new(tr(en, "Vyber formát", "Choose a format")).font(font(16., true)),
            );
        }
    }

    fn home(&mut self, ui: &mut Ui) {
        let small = self.p.compact || controls::compact(ui);
        let en = self.p.en;
        let fav = self.page == "favorites";
        let cats = !fav && !self.searching;
        if cats
            && self.storage.resume_button(ui, en)
            && let Some(i) = self.items.iter().position(|t| t["type"] == "disk")
        {
            self.open_tool(i);
            return;
        }
        if cats {
            if tabs(
                ui,
                "cats",
                &mut self.p.category,
                &[
                    tr(en, "Vše", "All"),
                    "Online",
                    tr(en, "Média", "Media"),
                    tr(en, "Obrázky", "Images"),
                    tr(en, "Další", "Other"),
                ],
            ) {
                self.p.group = 0;
            }
            ui.add_space(if small { 3. } else { 14. });
        }
        let groups: &[(&str, &str)] = match self.p.category {
            1 => &[
                ("yt", "YouTube"),
                ("tiktok", "TikTok"),
                ("twitch", "Twitch"),
                ("kick", "Kick"),
                ("instagram", "Instagram"),
                ("streamable", "Streamable"),
                ("dailymotion", "Dailymotion"),
                ("twitter", "X (Twitter)"),
            ],
            2 => &[("video", "Video"), ("audio", tr(en, "Zvuk", "Audio"))],
            4 => &[
                ("utils", tr(en, "Pomůcky", "Utilities")),
                ("text", "Text"),
                ("time", tr(en, "Čas a los", "Time & draw")),
            ],
            _ => &[],
        };
        let online = cats && self.p.category == 1;
        if online {
            self.platforms(ui, groups, small);
        } else if cats && !groups.is_empty() {
            tabs(
                ui,
                "groups",
                &mut self.p.group,
                &groups.iter().map(|(_, s)| *s).collect::<Vec<_>>(),
            );
            ui.add_space(if small { 3. } else { 10. });
        }
        let q = fold(&self.search);
        let cat = ["all", "online", "media", "images", "other"]
            .get(self.p.category)
            .copied()
            .unwrap_or("all");
        let query_changed = ui.data_mut(|d| {
            let prev = d.get_temp_mut_or_default::<String>(Id::new("last-query"));
            if *prev == q {
                false
            } else {
                prev.clone_from(&q);
                true
            }
        });
        scroll(
            ui,
            (cat, fav, self.searching, self.p.group),
            query_changed,
            |ui| {
                let screen = ui.ctx().input(|i| i.screen_rect().size());

                let n = if small {
                    1
                } else {
                    ((ui.available_width() + 8.) / 310.).floor().clamp(1., 4.) as usize
                };
                let n = if online { n.min(2) } else { n };
                let gap = if small { 0. } else { 8. };
                ui.spacing_mut().item_spacing.y = gap;
                let w = (ui.available_width() - gap * (n - 1) as f32) / n as f32;
                let h = if small {
                    if cats { 44. } else { 50. }
                } else {
                    if screen.x >= 900. { 68. } else { 60. }
                };
                let mut count = 0;
                let mut row = Rect::NOTHING;
                let mut order: Vec<_> = (0..self.items.len()).collect();
                let look = &self.p.look;
                if look.order == Order::Name {
                    order.sort_by_key(|&i| fold(self.items[i]["title"].as_str().unwrap_or("")));
                } else if cats {
                    order.sort_by_key(|&i| match self.items[i]["id"].as_str() {
                        Some("capture" | "clipping" | "narration") => 0,
                        Some(
                            "voice" | "wifimic" | "wificam" | "touchpad" | "clipboard" | "second"
                            | "ocr" | "speaker" | "translate",
                        ) => 1,
                        Some("island" | "pulse" | "portal" | "deck" | "pocket") => 1,
                        Some("disk" | "uninstall" | "sorter" | "filelink" | "clicker" | "screenshot") => 2,
                        Some("mixer" | "microphone" | "phone") => 2,
                        Some("display") => 2,
                        _ => 3,
                    });
                }
                // Stable sorts keep the order above within equal keys.
                match look.order {
                    Order::Favorites => order.sort_by_key(|&i| {
                        !self
                            .p
                            .favs
                            .contains(self.items[i]["id"].as_str().unwrap_or(""))
                    }),
                    Order::Used => order.sort_by_key(|&i| {
                        std::cmp::Reverse(
                            look.uses
                                .get(self.items[i]["id"].as_str().unwrap_or(""))
                                .copied()
                                .unwrap_or(0),
                        )
                    }),
                    _ => {}
                }
                for i in order {
                    let t = &self.items[i];
                    let id = t["id"].as_str().unwrap();
                    let has = self.p.favs.contains(id);
                    // Hidden tools stay reachable through search and favorites.
                    if (fav && !has) || (cats && self.p.look.hidden.contains(id)) {
                        continue;
                    }
                    if cats
                        && cat != "all"
                        && (t["category"] != cat
                            || groups.get(self.p.group).is_some_and(|(key, _)| {
                                if cat == "online" {
                                    !id.starts_with(key)
                                } else {
                                    t["group"] != *key
                                }
                            }))
                    {
                        continue;
                    }
                    let name = t["title"].as_str().unwrap();
                    let sub = t["sub"].as_str().unwrap();
                    if !matches_query(t, &q) {
                        continue;
                    }
                    let blocked = quant::engine::linux_unavailable(id);
                    let disabled = blocked.is_some();
                    if count % n == 0 {
                        row = ui.allocate_space(vec2(ui.available_width(), h)).1;
                    }
                    let rect = Rect::from_min_size(
                        row.min + vec2((count % n) as f32 * (w + gap), 0.),
                        vec2(w, h),
                    );
                    count += 1;
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    let star = Rect::from_center_size(
                        rect.right_top() + vec2(if small { -12. } else { -22. }, h / 2.),
                        vec2(if small { 24. } else { 30. }, 28.),
                    );
                    let mut res = ui.interact(
                        Rect::from_min_max(
                            rect.min,
                            rect.max - vec2(if small { 70. } else { 0. }, 0.),
                        ),
                        ui.id().with(id),
                        if disabled { Sense::hover() } else { Sense::click() },
                    );
                    if !disabled {
                        res = res.on_hover_cursor(CursorIcon::PointingHand);
                    }
                    let hover = if disabled {
                        ui.painter().rect_filled(
                            rect,
                            if small { 7 } else { 13 },
                            if small { BG } else { PANEL },
                        );
                        0.
                    } else {
                        fade(
                            ui,
                            rect,
                            if small { BG } else { PANEL },
                            &res,
                            if small { 7 } else { 13 },
                        )
                    };
                    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
                    let group = if t["category"] == "online" && id.ends_with("audio") {
                        "audio"
                    } else {
                        t["group"].as_str().unwrap_or("")
                    };
                    let tint = if disabled {
                        Color32::from_rgb(92, 92, 104)
                    } else {
                        match group {
                            "audio" => Color32::from_rgb(240, 185, 119),
                            "video" => Color32::from_rgb(133, 188, 255),
                            "utils" => DEFAULT_ACCENT,
                            "time" => Color32::from_rgb(114, 216, 224),
                            "text" => Color32::from_rgb(188, 178, 255),
                            _ if t["category"] == "images" => Color32::from_rgb(218, 162, 241),
                            _ => Color32::from_rgb(252, 156, 165),
                        }
                    };
                    if !small {
                        p.rect_filled(
                            Rect::from_center_size(rect.min + vec2(30., h / 2.), Vec2::splat(35.)),
                            10,
                            PANEL.lerp_to_gamma(tint, 0.12 + 0.12 * hover),
                        );
                        p.rect_stroke(
                            rect,
                            13,
                            Stroke::new(
                                1.0_f32,
                                LINE.lerp_to_gamma(Color32::from_rgb(68, 68, 77), hover),
                            ),
                            StrokeKind::Inside,
                        );
                    } else {
                        p.line_segment(
                            [
                                rect.left_bottom() - vec2(0., 0.5),
                                rect.right_bottom() - vec2(0., 0.5),
                            ],
                            Stroke::new(1.0_f32, Color32::from_rgb(30, 30, 35)),
                        );
                    }
                    self.icon(
                        &p,
                        if online {
                            if group == "audio" {
                                "ytaudio"
                            } else {
                                "ytvideo"
                            }
                        } else {
                            id
                        },
                        rect.min
                            + if small {
                                vec2(15., h / 2.)
                            } else {
                                vec2(30., h / 2.)
                            },
                        if small { 18. } else { 23. },
                        tint,
                    );
                    let bad = self.p.notes.contains_key(id)
                        || self.deps.get(id).is_some_and(|d| !d.is_empty());
                    let badge = Rect::from_center_size(
                        rect.right_top() + vec2(if small { -45. } else { -60. }, h / 2.),
                        Vec2::splat(if small { 26. } else { 30. }),
                    );
                    let report = ui
                        .interact(badge, ui.id().with(("report", id)), Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand);
                    let badge_hover = ui
                        .ctx()
                        .animate_bool(report.id.with("hover"), report.hovered());
                    let flagged = self.p.notes.contains_key(id);
                    let tip = if flagged {
                        tr(en, "Upravit poznámku", "Edit private note")
                    } else if bad {
                        tr(en, "Chybí součást nástroje", "Missing tool component")
                    } else {
                        tr(en, "Nahlásit chybu", "Report issue")
                    };
                    controls::tooltip(&report, tip);
                    report.widget_info(|| {
                        WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), tip)
                    });
                    if bad || badge_hover > 0. {
                        p.rect_filled(
                            badge,
                            7,
                            Color32::from_rgb(64, 29, 34).gamma_multiply(if bad {
                                1.
                            } else {
                                badge_hover
                            }),
                        );
                    }
                    self.icon(
                        &p,
                        "report",
                        badge.center(),
                        if small { 15. } else { 18. },
                        if bad {
                            RED
                        } else {
                            Color32::from_rgb(145, 145, 159).lerp_to_gamma(RED, badge_hover)
                        },
                    );
                    if let Some(key) = blocked {
                        let reason = tr(
                            en,
                            match key {
                                "limiter" => "Vyžaduje Windows WinDivert.",
                                "uninstall" => "Používá registry Windows.",
                                "restore" => "Vyžaduje Windows File Recovery.",
                                "wlayouts" => "Vyžaduje Hyprland.",
                                _ => "Wayland neumožňuje změnu barev monitoru.",
                            },
                            match key {
                                "limiter" => "Requires Windows WinDivert.",
                                "uninstall" => "Uses the Windows registry.",
                                "restore" => "Requires Windows File Recovery.",
                                "wlayouts" => "Requires Hyprland.",
                                _ => "Wayland does not expose monitor colour controls.",
                            },
                        );
                        controls::tooltip(
                            &res,
                            &format!(
                                "{} · {reason}",
                                tr(en, "Na Linuxu není dostupné", "Not available on Linux")
                            ),
                        );
                    }
                    let origin = rect.min
                        + if small {
                            vec2(32., h / 2. - 9.)
                        } else {
                            vec2(59., h / 2. - 10.)
                        };
                    let cp = p.with_clip_rect(
                        p.clip_rect()
                            .shrink2(vec2(if small { 0. } else { 8. }, 0.))
                            .intersect(Rect::from_min_max(
                                rect.min,
                                rect.max - vec2(if small { 72. } else { 2. }, 0.),
                            )),
                    );
                    let room = rect.right() - origin.x - if small { 75. } else { 78. };
                    for (content, location, size, color, bold) in [
                        (
                            name,
                            origin,
                            if small {
                                13.
                            } else if screen.x >= 900. {
                                16.
                            } else {
                                14.
                            },
                            if disabled {
                                Color32::from_rgb(116, 116, 128)
                            } else {
                                TEXT
                            },
                            true,
                        ),
                        (
                            sub,
                            origin + vec2(0., if small { 18. } else { 22. }),
                            if screen.x >= 900. && !small { 13. } else { 12. },
                            if disabled {
                                Color32::from_rgb(86, 86, 98)
                            } else {
                                MUTED
                            },
                            false,
                        ),
                    ] {
                        let g = controls::single_line(ui, content, font(size, bold), color, room);
                        let pos = location - vec2(0., g.size().y * 0.5);
                        if g.elided
                            && res
                                .ctx
                                .pointer_hover_pos()
                                .is_some_and(|p| Rect::from_min_size(pos, g.size()).contains(p))
                        {
                            controls::tooltip(&res, content);
                        }
                        cp.galley(pos, g, color);
                    }
                    let mut fav_btn = ui.interact(
                        star,
                        ui.id().with(("star", id)),
                        if disabled { Sense::hover() } else { Sense::click() },
                    );
                    if !disabled {
                        fav_btn = fav_btn.on_hover_cursor(CursorIcon::PointingHand);
                    }
                    let hover = if disabled {
                        0.
                    } else {
                        ui.ctx()
                            .animate_bool(fav_btn.id.with("glow"), fav_btn.hovered())
                    };
                    if hover > 0. {
                        p.rect_filled(star, 7, Color32::from_rgb(41, 41, 47).gamma_multiply(hover));
                    }
                    self.icon(
                        &p,
                        if has { "starred" } else { "favorites" },
                        star.center(),
                        (if small { 15. } else { 18. }) * (1. + 0.10 * hover),
                        if disabled {
                            Color32::from_rgb(70, 70, 80)
                        } else if has {
                            Color32::from_rgb(255, 205, 118)
                        } else {
                            Color32::from_rgb(145, 145, 159).lerp_to_gamma(TEXT, hover)
                        },
                    );
                    if fav_btn.clicked() {
                        if has {
                            self.p.favs.remove(id);
                        } else {
                            self.p.favs.insert(id.into());
                        }
                    }
                    if report.clicked() {
                        self.record.private_note = flagged;
                        self.selected = i;
                        self.go("report");
                        break;
                    }
                    if res.clicked() {
                        self.open_tool(i);
                        break;
                    }
                    let mut hide = false;
                    res.context_menu(|ui| {
                        let hidden = self.p.look.hidden.contains(id);
                        if ui
                            .button(if hidden {
                                tr(en, "Zobrazit v nabídce", "Show in the menu")
                            } else {
                                tr(en, "Skrýt z nabídky", "Hide from the menu")
                            })
                            .clicked()
                        {
                            hide = true;
                            ui.close_menu();
                        }
                    });
                    if hide && !self.p.look.hidden.remove(id) {
                        self.p.look.hidden.insert(id.into());
                    }
                }
                if count == 0 {
                    ui.add_space(24.);
                    ui.spacing_mut().item_spacing.y = 9.;
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new(if fav {
                                tr(
                                    en,
                                    "Oblíbené nástroje přidáš hvězdičkou.",
                                    "Use the star to add favorites.",
                                )
                            } else {
                                tr(
                                    en,
                                    "Žádný nástroj neodpovídá hledání.",
                                    "No matching tools.",
                                )
                            })
                            .color(MUTED),
                        );
                        if self.searching
                            && ui
                                .button(tr(en, "Vymazat hledání", "Clear search"))
                                .clicked()
                        {
                            self.search.clear();
                            ui.memory_mut(|m| m.request_focus(search_id()));
                        }
                    });
                }
            },
        );
    }
    pub fn draw(&mut self, ctx: &Context) {
        popup::begin_frame(ctx, self.p.en);
        if self.guide.open {
            self.guide_ui(ctx);
            return;
        }
        if self.hello {
            self.hello_ui(ctx);
            return;
        }
        if !self.win_synced {
            let synced = {
                #[cfg(not(windows))]
                {
                    if std::env::var_os("WAYLAND_DISPLAY").is_some() && hypr_available() {
                        let size = if self.p.compact {
                            vec2(476., 300.)
                        } else {
                            Vec2::from(self.p.size).max(vec2(580., 340.))
                        };
                        let saved = self.p.positions[self.p.compact as usize].map(Pos2::from);
                        hypr_apply_geometry(size, saved)
                    } else {
                        true
                    }
                }
                #[cfg(windows)]
                {
                    true
                }
            };
            if synced || self.win_sync_tries > 100 {
                self.win_synced = true;
            } else {
                self.win_sync_tries = self.win_sync_tries.saturating_add(1);
                ctx.request_repaint_after(std::time::Duration::from_millis(30));
            }
        }
        if let Some((start, a, b)) = self.animate {
            // Follows the chosen speed. 0.18 s with the default animations.
            let time = ctx.style().animation_time * 1.4;
            let x = if time > 0. {
                (start.elapsed().as_secs_f32() / time).min(1.)
            } else {
                1.
            };
            eframe::SMOOTH.store(true, SeqCst);
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(
                a + (b - a) * (1. - (1. - x).powi(3)),
            ));
            if x >= 1. {
                self.animate = None;
                ctx.send_viewport_cmd(ViewportCommand::Resizable(!self.p.compact));
            } else {
                ctx.request_repaint()
            }
        } else if !self.first
            && ctx.input(|i| {
                !i.viewport().fullscreen.unwrap_or(false)
                    && !i.viewport().minimized.unwrap_or(false)
                    && !i.viewport().maximized.unwrap_or(false)
            })
        {
            if let Some(r) = ctx.input(|i| i.viewport().outer_rect) {
                if r.left() > -10000. {
                    self.p.positions[self.p.compact as usize] = Some(r.min.into());
                }
            }
            if !self.p.compact {
                let d = ctx.input(|i| i.screen_rect().size());
                if d.x >= 476. && d.y >= 300. {
                    self.p.size = d.into()
                }
            }
        }
        if self.vision.editor(ctx, self.p.en) {
            return;
        }
        if self.preview.is_some() {
            CentralPanel::default()
                .frame(Frame::new().fill(BG))
                .show(ctx, |ui| self.preview_ui(ui));
            return;
        }
        if self.page == "tool"
            && self.items[self.selected]["id"] == "finder"
            && self.tool.inspecting()
            && ctx.input(|i| i.screen_rect().width() < 580.)
            && self.animate.is_none()
        {
            if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::M)) {
                self.toggle();
                return;
            }
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.tool = Default::default();
                self.notice.clear();
                return;
            }
            CentralPanel::default()
                .frame(Frame::new().fill(BG).inner_margin(9))
                .show(ctx, |ui| {
                    ui.spacing_mut().item_spacing = vec2(6., 6.);
                    self.feedback_ui(ui);
                    self.tool_ui(ui);
                });
            return;
        }
        if self.page == "library"
            && self.files.dirty
            && self.delete.is_none()
            && self.files.rename.is_none()
            && !self.files.pending
        {
            self.library_load()
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            if self.click_session.active() {
                clicker::click_stop();
            } else if self.delete.is_some() || self.files.rename.is_some() {
                self.cancel_file_edit();
                self.notice.clear()
            } else if self.page != "tools" || self.searching {
                self.go("tools")
            } else if self.tray.is_some() {
                self.a.visible(false)
            }
        }
        let small = self.p.compact || ctx.input(|i| i.screen_rect().width() < 580.);
        if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::K)) {
            if !self.searching {
                self.go("tools");
                self.searching = true;
            }
            let id = search_id();
            ctx.memory_mut(|m| m.request_focus(id));
            if let Some(mut state) = TextEdit::load_state(ctx, id) {
                use eframe::egui::text::{CCursor, CCursorRange};
                state.cursor.set_char_range(Some(CCursorRange::two(
                    CCursor::new(0),
                    CCursor::new(self.search.chars().count()),
                )));
                state.store(ctx, id);
            }
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::M)) {
            self.toggle()
        }
        let screen = ctx.input(|i| i.screen_rect().size());
        let pad = if small {
            14.
        } else if screen.x <= 760. {
            15.
        } else if screen.x <= 920. {
            20.
        } else {
            28.
        };
        SidePanel::left("nav")
            .exact_width(if small {
                129.
            } else if screen.x <= 760. {
                140.
            } else if screen.x <= 920. {
                165.
            } else {
                189.
            })
            .resizable(false)
            .frame(Frame::new().fill(Color32::from_rgb(16, 16, 19)))
            .show(ctx, |ui| self.nav(ui));
        CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(BG)
                    .inner_margin(Margin::symmetric(pad as i8, 0)),
            )
            .show(ctx, |ui| {
                ui.style_mut()
                    .text_styles
                    .insert(TextStyle::Body, font(if small { 13. } else { 14. }, false));
                ui.style_mut()
                    .text_styles
                    .insert(TextStyle::Button, font(if small { 12. } else { 13. }, true));
                ui.spacing_mut().interact_size.y = if small { 26. } else { 34. };
                ui.spacing_mut().item_spacing.y = 0.;
                let r = ui
                    .allocate_space(vec2(
                        ui.available_width(),
                        if small {
                            45.
                        } else if screen.x <= 760. {
                            57.
                        } else if screen.x <= 920. {
                            66.
                        } else {
                            81.
                        },
                    ))
                    .1;
                self.header(ui, r);
                ui.spacing_mut().item_spacing = if small { vec2(6., 7.) } else { vec2(10., 10.) };
                self.feedback_ui(ui);
                if self.phone.sharing()
                    && (self.page != "tool" || self.items[self.selected]["type"] != "phone")
                    && self.phone.banner(ui, self.p.en)
                    && let Some(i) = self.items.iter().position(|t| t["type"] == "phone")
                {
                    self.open_tool(i);
                }
                let home = self.page == "tools" || self.page == "favorites";
                let limit = if home {
                    1296.
                } else if self.page == "library" {
                    ui.available_width()
                } else {
                    972.
                };
                let mut region = ui.available_rect_before_wrap();
                if region.width() > limit {
                    let inset = (region.width() - limit) / 2.;
                    region = region.shrink2(vec2(inset, 0.));
                }
                let mut body = ui.new_child(UiBuilder::new().max_rect(region));
                let ui = &mut body;
                if home {
                    ui.spacing_mut().item_spacing.y = if small { 1. } else { 10. };
                    self.home(ui);
                    return;
                }

                if matches!(self.page.as_str(), "capture" | "clipping" | "settings") {
                    self.record_tabs(ui);
                    if self.page != "settings" || self.record.keys_page {
                        self.apply_bar(ui);
                    }
                }
                let key = (
                    (
                        self.page.clone(),
                        self.record.keys_page,
                        (self.record.status_page, self.record.look_page),
                        self.files.filter.clone(),
                        self.files.query.clone(),
                    ),
                    self.selected,
                    self.record.tab,
                    self.click_session.active(),
                    self.click_session.tab,
                    self.display.tab,
                    self.mixer.tab(),
                    (self.phone.sharing(), self.connect.active()),
                    self.sorter.screen(),
                    (self.share.active(), self.storage.screen()),
                );
                scroll(ui, key, false, |ui| {
                    ui.set_min_width(ui.available_width());
                    let card = !small && ui.available_width() > 360. && self.page != "library";
                    let frame = if card {
                        Frame::new()
                            .fill(PANEL)
                            .stroke(Stroke::new(1.0_f32, LINE))
                            .corner_radius(12)
                            .inner_margin(Margin::symmetric(
                                24,
                                match self.page.as_str() {
                                    "capture" | "clipping" => 12,
                                    "settings" => 18,
                                    _ => 24,
                                },
                            ))
                    } else {
                        Frame::NONE
                    };
                    frame.show(ui, |ui| {
                        let allowed = ui.available_width();
                        ui.set_min_width(allowed);
                        match self.page.as_str() {
                            "settings" if self.record.keys_page => self.record_ui(ui),
                            "settings" if self.record.status_page => self.status_ui(ui),
                            "settings" if self.record.look_page => self.look_ui(ui),
                            "settings" => self.settings(ui),
                            "report" => self.report(ui),
                            "capture" | "clipping" => self.record_ui(ui),
                            "library" => self.library_ui(ui),
                            _ => self.tool_ui(ui),
                        }
                        #[cfg(test)]
                        assert!(
                            ui.min_rect().width() <= allowed + 1.,
                            "overflow {} {} {} {} / {}",
                            self.page,
                            self.selected,
                            self.p.en,
                            ui.min_rect().width(),
                            allowed
                        );
                    });
                    if ui.available_height() < 1. {
                        ui.add_space(12.);
                    }
                });
            });
    }
}
