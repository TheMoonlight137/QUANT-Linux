use super::*;
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Sample {
    pid: u32,
    reserved: u32,
    bytes: u64,
}
unsafe extern "C" {
    fn ql_rates(session: usize, out: *mut Sample, capacity: u32) -> i32;
}
pub(super) struct Target {
    pub name: String,
    pub pid: u32,
    pub created: u64,
}
impl Target {
    pub fn alive(&self) -> bool {
        self.created != 0 && unsafe { ql_birth(self.pid) } == self.created
    }
}
#[derive(Default)]
pub(super) struct Picker {
    pub open: bool,
    tab: usize,
    search: String,
    monitor: Option<Session>,
    refreshed: Option<Instant>,
    rows: Vec<Row>,
    measured: bool,
    error: Option<String>,
    #[cfg(test)]
    demo: bool,
}
#[derive(Clone, Default)]
struct Row {
    name: String,
    pid: u32,
    parent: String,
    count: usize,
    speed: u64,
}
fn list(rows: &[Row], individual: bool, query: &str) -> Vec<Row> {
    let q = query.trim().to_lowercase();
    let mut out: Vec<Row> = vec![];
    let mut groups = HashMap::<String, usize>::new();
    for r in rows {
        let key = r.name.to_lowercase();
        if !key.contains(&q) && !(individual && r.pid.to_string().contains(&q)) {
            continue;
        }
        if individual {
            out.push(r.clone());
            continue;
        }
        if let Some(&i) = groups.get(&key) {
            out[i].count += 1;
            out[i].speed += r.speed;
        } else {
            groups.insert(key, out.len());
            out.push(Row {
                name: r.name.clone(),
                count: 1,
                speed: r.speed,
                ..Default::default()
            });
        }
    }
    out.sort_by_cached_key(|r| (std::cmp::Reverse(r.speed), r.name.to_lowercase(), r.pid));
    out
}
fn speed(bytes: u64, s: &Settings) -> String {
    let rate = bytes as f64 / 125. / s.divisor();
    if rate > 0. && rate < 0.01 {
        format!("<0.01 {}", s.unit())
    } else {
        format!("{rate:.2} {}", s.unit())
    }
}
impl Picker {
    fn monitor(&mut self, en: bool) {
        let key = wide(&uuid::Uuid::new_v4().to_string());
        let id = unsafe { ql_start(key.as_ptr(), wide("").as_ptr(), -1, 0, 0) };
        if id == 0 {
            self.error = Some(
                tr(
                    en,
                    "Měření vyžaduje souhlas správce.",
                    "Measurement requires administrator approval.",
                )
                .into(),
            );
        } else {
            self.monitor = Some(Session(id));
            self.error = None;
            self.refreshed = None;
        }
    }
    fn refresh(&mut self, ui: &Ui, en: bool) {
        #[cfg(test)]
        if self.demo {
            return;
        }
        ui.ctx().request_repaint_after(Duration::from_millis(500));
        if self
            .refreshed
            .is_some_and(|t| t.elapsed() < Duration::from_millis(950))
            || ui.input(|i| i.pointer.any_down())
        {
            return;
        }
        self.refreshed = Some(Instant::now());
        let mut rates = HashMap::new();
        if let Some(session) = &self.monitor {
            let mut samples = [Sample::default(); 1024];
            let n = unsafe { ql_rates(session.0, samples.as_mut_ptr(), samples.len() as u32) };
            if n >= 0 {
                self.measured = true;
                for sample in &samples[..n as usize] {
                    rates.insert(sample.pid, sample.bytes);
                }
            } else if n == -1 {
                self.monitor = None;
                self.measured = false;
                self.error = Some(
                    tr(
                        en,
                        "Windows měření ukončil. Zkus ho znovu zapnout.",
                        "Windows stopped measuring. Try starting it again.",
                    )
                    .into(),
                );
            } else if self.measured {
                return;
            }
        }
        let processes = mixer::processes();
        self.rows = processes
            .iter()
            .filter(|(pid, (name, _))| {
                **pid > 0 && !name.is_empty() && name.encode_utf16().count() < 256
            })
            .map(|(&pid, (name, parent))| Row {
                name: format!("{name}.exe"),
                pid,
                parent: processes
                    .get(parent)
                    .map(|p| p.0.clone())
                    .unwrap_or_default(),
                speed: rates.get(&pid).copied().unwrap_or_default(),
                count: 1,
            })
            .collect();
    }
}
impl Panel {
    pub fn leave(&mut self) {
        self.picker = Picker::default();
    }
    pub(super) fn target_row(
        &mut self,
        ui: &mut Ui,
        en: bool,
        s: &Settings,
        live: bool,
        pending: bool,
    ) {
        let small = controls::compact(ui);
        let r = ui
            .allocate_space(vec2(ui.available_width(), if small { 30. } else { 40. }))
            .1;
        let right = r.with_min_x(r.right() - if small { 112. } else { 155. });
        let left = r.with_max_x(right.left() - ui.spacing().item_spacing.x);
        let name = if let Some(t) = &self.target {
            format!("PID {} · {}", t.pid, t.name)
        } else if s.image.is_empty() {
            tr(en, "Celý počítač", "Whole PC").into()
        } else {
            s.image.clone()
        };
        let can_select = !live && !pending;
        let resp = ui.interact(
            left,
            ui.id().with("choose-target"),
            if can_select {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        ui.painter().rect(
            left,
            8,
            layout::FIELD,
            Stroke::new(1_f32, if resp.hovered() { MUTED } else { LINE }),
            StrokeKind::Inside,
        );
        let text = controls::single_line(
            ui,
            &name,
            controls::font(if small { 12. } else { 14. }, true),
            TEXT,
            left.width() - 35.,
        );
        ui.painter().galley(
            left.left_center() + vec2(10., -text.size().y / 2.),
            text,
            TEXT,
        );
        if can_select {
            let p = left.right_center() - vec2(14., 0.);
            ui.painter().add(Shape::line(
                vec![p + vec2(-4., -2.), p + vec2(0., 2.), p + vec2(4., -2.)],
                Stroke::new(1.5_f32, MUTED),
            ));
            if resp
                .clone()
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                self.picker.open = true;
                self.picker.tab = usize::from(self.target.is_some());
            }
        }
        resp.on_hover_text(name);
        if !pending
            && controls::choice(ui, right, tr(en, "Kdo stahuje?", "Downloads"), false)
                .on_hover_text(tr(
                    en,
                    "Živé rychlosti podle PID · vyžaduje správce",
                    "Live rates by PID · requires administrator approval",
                ))
                .clicked()
        {
            self.picker.open = true;
            self.picker.tab = 1;
            self.picker.monitor(en);
        }
    }
    pub(super) fn picker_ui(&mut self, ui: &mut Ui, en: bool, s: &mut Settings, live: bool) {
        let small = controls::compact(ui);
        let p = &mut self.picker;
        p.refresh(ui, en);
        let r = ui
            .allocate_space(vec2(ui.available_width(), if small { 30. } else { 40. }))
            .1;
        let back = r.with_max_x(r.left() + if small { 59. } else { 80. });
        if controls::choice(ui, back, tr(en, "Zpět", "Back"), false).clicked()
            || ui.input(|i| i.key_pressed(Key::Escape))
        {
            self.leave();
            return;
        }
        let search = r.with_min_x(back.right() + ui.spacing().item_spacing.x);
        controls::place(
            ui,
            search,
            TextEdit::singleline(&mut p.search)
                .vertical_align(Align::Center)
                .margin(Margin::symmetric(8, 5))
                .desired_width(search.width() - 16.)
                .hint_text(tr(en, "Název aplikace nebo PID", "App name or PID")),
        );
        if !p.search.is_empty() && p.search.bytes().all(|c| c.is_ascii_digit()) {
            p.tab = 1
        }
        controls::tabs(
            ui,
            "scope",
            &mut p.tab,
            &[tr(en, "Aplikace", "Apps"), tr(en, "Procesy", "Processes")],
        );
        // tabs uses an exact-height row without trailing item spacing.
        ui.add_space(ui.spacing().item_spacing.y);
        if let Some(e) = &p.error {
            ui.colored_label(RED, e);
        }
        let r = ui
            .allocate_space(vec2(ui.available_width(), if small { 30. } else { 40. }))
            .1;
        let all = r.with_max_x(r.left() + if small { 116. } else { 156. });
        if !live && controls::choice(ui, all, tr(en, "Celý počítač", "Whole PC"), false).clicked()
        {
            self.target = None;
            s.image.clear();
            self.failure = None;
            self.leave();
            return;
        }
        if live {
            ui.painter().text(
                all.left_center(),
                Align2::LEFT_CENTER,
                tr(en, "Limit je zapnutý", "Limit active"),
                controls::font(12., true),
                green(),
            );
        }
        let right = r.with_min_x(all.right() + ui.spacing().item_spacing.x);
        if !p.measured && p.monitor.is_none() {
            if controls::choice(
                ui,
                right,
                tr(en, "Měřit jako správce", "Measure as admin"),
                false,
            )
            .clicked()
            {
                p.monitor(en);
            }
        } else {
            ui.painter().text(
                right.right_center(),
                Align2::RIGHT_CENTER,
                if p.measured {
                    tr(en, "↓  Podle stahování", "↓  Download rate")
                } else {
                    tr(en, "Měřím…", "Measuring…")
                },
                controls::font(12., true),
                green(),
            );
        }
        let rows = list(&p.rows, p.tab == 1, &p.search);
        let peak = rows.first().map_or(0, |r| r.speed);
        if rows.is_empty() {
            ui.label(tr(en, "Žádná shoda", "No matches"));
            return;
        }
        let mut selected = None;
        let height = if small { 36. } else { 41. };
        let visible = if small { 3. } else { 6. };
        let max_height = visible * height + (visible - 1.) * ui.spacing().item_spacing.y;
        ScrollArea::vertical()
            .id_salt(("traffic", p.tab, p.search.clone()))
            .max_height(max_height)
            .auto_shrink([false, true])
            .show_rows(ui, height, rows.len(), |ui, range| {
                for idx in range {
                    let row = &rows[idx];
                    let r = ui.allocate_space(vec2(ui.available_width() - 5., height)).1;
                    let resp = ui.interact(
                        r,
                        ui.id().with((&row.name, row.pid)),
                        if live { Sense::hover() } else { Sense::click() },
                    );
                    let bg = if resp.hovered() && !live {
                        LINE
                    } else {
                        layout::FIELD
                    };
                    ui.painter().rect_filled(r, 7, bg);
                    if row.speed > 0 {
                        let fraction = row.speed as f32 / peak as f32;
                        let bar = r.with_max_x(r.left() + (r.width() * fraction).max(3.));
                        ui.painter().rect_filled(
                            bar,
                            7,
                            Color32::from_rgba_unmultiplied(57, 198, 148, 30),
                        );
                    }
                    let label = if row.pid != 0 {
                        format!("PID {}", row.pid)
                    } else {
                        format!("× {}", row.count)
                    };
                    let font = controls::font(if small { 11. } else { 13. }, false);
                    let inset = if small { 10. } else { 14. };
                    let right = r.right() - inset;
                    let x = if p.measured {
                        right - if small { 96. } else { 130. }
                    } else {
                        right
                    };
                    let w = (x - r.left() - if small { 86. } else { 113. }).max(28.);
                    let title = controls::single_line(
                        ui,
                        &row.name,
                        controls::font(if small { 12. } else { 14. }, true),
                        TEXT,
                        w,
                    );
                    ui.painter().galley(
                        r.left_center() + vec2(inset, -title.size().y / 2.),
                        title,
                        TEXT,
                    );
                    ui.painter().text(
                        pos2(x, r.center().y),
                        Align2::RIGHT_CENTER,
                        label,
                        font,
                        MUTED,
                    );
                    if p.measured {
                        ui.painter().text(
                            pos2(right, r.center().y),
                            Align2::RIGHT_CENTER,
                            speed(row.speed, s),
                            controls::font(if small { 11. } else { 13. }, true),
                            if row.speed > 0 { green() } else { MUTED },
                        );
                    }
                    let tip = if row.parent.is_empty() {
                        row.name.clone()
                    } else {
                        format!(
                            "{}  ·  {} {}",
                            row.name,
                            tr(en, "Spustil", "Parent"),
                            row.parent
                        )
                    };
                    if !live && resp.clicked() {
                        selected = Some(row.clone());
                    }
                    resp.on_hover_text(tip);
                }
            });
        if let Some(row) = selected {
            if row.pid == 0 {
                s.image = row.name;
                self.target = None;
            } else {
                let created = unsafe { ql_birth(row.pid) };
                if created == 0 {
                    p.error = Some(
                        tr(
                            en,
                            "Proces skončil nebo je chráněný. Vyber aplikaci.",
                            "Process exited or is protected. Choose the app.",
                        )
                        .into(),
                    );
                    return;
                }
                self.target = Some(Target {
                    name: row.name,
                    pid: row.pid,
                    created,
                });
            }
            self.failure = None;
            self.leave();
        }
    }
    #[cfg(test)]
    pub fn demo(&mut self, show: bool) {
        self.leave();
        if show {
            let p = &mut self.picker;
            p.open = true;
            p.demo = true;
            p.measured = true;
            p.tab = 1;
            p.rows = [
                ("steam.exe", 6284, 7_250_000),
                ("chrome.exe", 4316, 2_050_000),
                ("chrome.exe", 9456, 55000),
                ("Discord.exe", 7820, 12000),
                ("chrome.exe", 4152, 0),
                ("explorer.exe", 4096, 0),
            ]
            .into_iter()
            .map(|(name, pid, speed)| Row {
                name: name.into(),
                pid,
                speed,
                ..Default::default()
            })
            .collect();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separate_and_group() {
        let mut p = Panel::default();
        p.demo(true);
        let rows = &p.picker.rows;
        let by_pid = list(rows, true, "chrome");
        assert_eq!(by_pid.len(), 3);
        assert_eq!(by_pid[0].pid, 4316);
        assert_eq!(list(rows, true, "9456")[0].speed, 55000);
        let by_app = list(rows, false, "Chrome");
        assert_eq!(by_app.len(), 1);
        assert_eq!(by_app[0].speed, 2105000);
        assert_eq!(by_app[0].count, 3);
    }
    #[cfg(windows)]
    #[test]
    fn current_instance() {
        let pid = std::process::id();
        let mut t = Target {
            name: "test".into(),
            pid,
            created: unsafe { ql_birth(pid) },
        };
        assert!(t.alive());
        t.created += 1;
        assert!(!t.alive());
    }
}
