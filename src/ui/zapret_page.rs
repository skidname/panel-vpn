use super::*;
use crate::{
    chrome::{self, Icon},
    routes::CATALOG,
    zapret,
};

const PICK_SERVICE: &str = if cfg!(feature = "arch-desktop") {
    "Выберите Discord или YouTube"
} else {
    "Выберите Discord или YouTube для «Запрета»"
};

impl App {
    pub(super) fn zap_animating(&self) -> bool {
        self.page == ZAPRET
            && self.motion
            && self
                .zap_motion
                .is_some_and(|(_, at)| at.elapsed().as_secs_f32() < 0.94)
    }

    pub(super) fn start_standalone(&mut self) {
        if self.busy || self.active() || self.standalone.is_some() {
            return;
        }
        if !self.rules.zap.valid() {
            self.notify(PICK_SERVICE);
            return;
        }
        if !engine::admin() {
            match crate::elevate(self.hwnd, w!("--resume-zapret")) {
                Ok(()) => unsafe {
                    self.tray.remove();
                    DestroyWindow(self.hwnd);
                },
                Err(e) => {
                    self.record_error(e);
                    self.notify(e);
                }
            }
            return;
        }
        self.busy = true;
        self.starting_standalone = true;
        let tx = self.events.0.clone();
        let hwnd = self.hwnd as usize;
        let settings = self.rules.zap;
        thread::spawn(move || {
            let _ = tx.send(Event::Standalone(zapret::Standalone::start(settings)));
            crate::wake_window(hwnd);
        });
    }
    pub(super) fn zap_action(&mut self, act: Act) {
        if self.page != ZAPRET {
            return;
        }
        self.notice.clear();
        match act {
            Act::ZapManual if !self.active() && !self.busy => {
                if self.standalone.take().is_some() {
                    return;
                }
                if !self.zap_draft.valid() {
                    self.notify(PICK_SERVICE);
                    return;
                }
                let old = self.rules.zap;
                self.rules.zap = self.zap_draft;
                if !self.remember() {
                    self.rules.zap = old;
                    return;
                }
                self.start_standalone();
            }
            Act::ZapManual if self.resume_standalone => {
                self.resume_standalone = false;
                self.notify(if cfg!(feature = "arch-desktop") {
                    "Автозапуск после отключения VPN отменён"
                } else {
                    "После отключения VPN «Запрет» не запустится"
                });
            }
            Act::ZapSwitch => {
                self.zap_draft.enabled = !self.zap_draft.enabled;
                self.zap_motion = Some((4, Instant::now()));
            }
            Act::ZapChoice(i, value) if i < 4 => {
                if self.zap_draft.selected[i] != value {
                    self.zap_draft.selected[i] = value;
                    self.zap_motion = Some((i, Instant::now()));
                }
            }
            Act::ZapSave => {
                let draft = self.zap_draft;
                if (draft.enabled || self.standalone.is_some()) && !draft.valid() {
                    self.notify(PICK_SERVICE);
                    return;
                }
                let old = self.rules.zap;
                let restart = self.active()
                    && self.mode == Mode::Tun
                    && (old != draft
                        || (draft.enabled && !self.core.as_ref().is_some_and(Core::zap_running)));
                // Do not tear down a working VPN for a known conflict.
                #[cfg(not(feature = "arch-desktop"))]
                if restart && draft.enabled {
                    let result = zapret::verify(&engine::core_path().with_file_name("zapret"))
                        .and_then(|_| {
                            if self.core.as_ref().is_some_and(Core::zap_running) {
                                Ok(())
                            } else {
                                zapret::check_other()
                            }
                        });
                    if let Err(e) = result {
                        self.record_error(e);
                        self.notify(e);
                        return;
                    }
                }
                self.rules.zap = draft;
                if !self.remember() {
                    self.rules.zap = old;
                    return;
                }
                if !draft.valid() {
                    self.resume_standalone = false;
                }
                if self.standalone.is_some() && old.selected[..2] != draft.selected[..2] {
                    self.standalone.take();
                    self.start_standalone();
                } else if self.standalone.is_some() {
                    self.notify("Настройки сохранены");
                } else if restart {
                    self.connect();
                } else if draft.enabled && self.mode != Mode::Tun {
                    self.notify("Выберите VPN (TUN) на обзоре");
                } else if draft.enabled && !self.active() {
                    self.notify("Сохранено до старта VPN");
                } else {
                    self.notify("Настройки сохранены");
                }
            }
            _ => (),
        }
    }

    fn zap_age(&self, i: usize) -> f32 {
        if !self.motion {
            return 2.;
        }
        self.zap_motion
            .filter(|(row, _)| *row == i)
            .map_or(2., |(_, at)| at.elapsed().as_secs_f32())
    }

    pub(super) fn zap_page(&mut self, c: &Canvas) {
        if self.editor.logos.is_none() {
            self.editor.logos = Flags::logos();
        }
        let (w, h) = self.size();
        let pad = self.responsive(18., 28.);
        let width = w - 2. * pad;
        let edge = w - pad;
        let top = self.responsive(83., 80.);
        let draft = self.zap_draft;
        let on = self.core.as_ref().is_some_and(Core::zap_running);
        let dirty = draft != self.rules.zap;
        let needs_restart =
            self.active() && self.mode == Mode::Tun && (dirty || draft.enabled != on);
        let manual = self.standalone.is_some();
        let status = if self.starting_standalone {
            "Запуск…"
        } else if self.connecting() {
            "Подключение…"
        } else if dirty {
            "Не сохранено"
        } else if manual {
            "Без VPN"
        } else if on {
            "Работает"
        } else if !self.rules.zap.enabled {
            "Выключен"
        } else if self.mode != Mode::Tun {
            "Нужен TUN"
        } else if self.active() {
            "Остановлен"
        } else {
            "Ждёт VPN"
        };
        c.text(
            if cfg!(feature = "arch-desktop") {
                "Прямой доступ"
            } else {
                "Запрет"
            },
            Rect(pad, top, width - 144., 38.),
            self.responsive(
                if cfg!(feature = "arch-desktop") {
                    19.
                } else {
                    22.
                },
                27.,
            ),
            true,
            c.ink,
            0,
        );
        let badge = c.width(status, 12., true).ceil() + 29.;
        let accent = if (on || manual) && !dirty {
            if self.dark {
                0xff50deb0
            } else {
                0xff007958
            }
        } else {
            c.muted
        };
        c.rounded(
            Rect(edge - badge, top + 6., badge, 26.),
            13.,
            mix(c.bg, accent, 0.11),
        );
        c.dot(edge - badge + 12., top + 19., 3., accent);
        c.text(
            status,
            Rect(edge - badge + 21., top + 6., badge - 24., 26.),
            12.,
            true,
            accent,
            0,
        );

        let master = Rect(pad, top + 53., width, 64.);
        let mid = master.1 + 32.;
        let toggle = Act::ZapSwitch;
        c.rounded(master, 16., mix(c.card, c.ink, self.heat(toggle) * 0.035));
        chrome::icon(c, Icon::Admin, pad + 24., mid, c.muted);
        c.text(
            "Запускать вместе с VPN",
            Rect(pad + 45., mid - 22., width - 112., 23.),
            14.,
            true,
            c.ink,
            0,
        );
        c.text(
            "Только в режиме VPN (TUN)",
            Rect(pad + 45., mid + 1., width - 112., 20.),
            12.,
            false,
            c.muted,
            0,
        );
        let ease = |age: f32| 0.5 - 0.5 * ((age / 0.18).min(1.) * std::f32::consts::PI).cos();
        let t = ease(self.zap_age(4));
        let progress = if draft.enabled { t } else { 1. - t };
        let sx = edge - 56.;
        c.rounded(
            Rect(sx, mid - 11., 40., 22.),
            11.,
            mix(c.muted, c.ink, progress),
        );
        c.dot(
            sx + 11. + 18. * progress,
            mid,
            8.,
            mix(if self.dark { 0xffffffff } else { c.bg }, c.bg, progress),
        );
        self.hits.push((master, toggle));

        let standalone_y = top + 126.;
        let show_action = !self.active() || self.resume_standalone;
        let detail = if manual {
            if draft.enabled {
                "При подключении перейдёт в TUN"
            } else {
                "При подключении VPN встанет на паузу"
            }
        } else if self.resume_standalone {
            "Возобновится после отключения VPN"
        } else if self.active() {
            "Доступен после отключения VPN"
        } else if cfg!(feature = "arch-desktop") {
            "Локальный TUN без подписки"
        } else {
            "Подписка на сервер не нужна"
        };
        let space = width - if show_action { 119. } else { 0. };
        c.text(
            "Без VPN",
            Rect(pad + 4., standalone_y, space, 23.),
            14.,
            true,
            c.ink,
            0,
        );
        c.text(
            detail,
            Rect(pad + 4., standalone_y + 21., space, 20.),
            12.,
            false,
            c.muted,
            0,
        );
        if show_action {
            let label = if manual {
                "Остановить"
            } else if self.resume_standalone {
                "Отменить"
            } else if self.starting_standalone {
                "Запуск…"
            } else {
                "Запустить"
            };
            self.button(
                c,
                Rect(edge - 112., standalone_y + 4., 112., 33.),
                Act::ZapManual,
                label,
                !self.busy,
                !manual && !self.resume_standalone,
                13.,
            );
        }
        let list = top + 179.;
        let row = (h - 122. - list) / 4.;
        for (i, detail) in [
            "Приложение и сайт",
            "Видео и сайт",
            "Приложение и сайт",
            "Приложение и сайт",
        ]
        .iter()
        .enumerate()
        {
            let entry = zapret::item(i);
            let id = CATALOG.iter().position(|e| e.id == entry.id).unwrap();
            let y = list + row * i as f32;
            let mid = y + row * 0.5;
            if i > 0 {
                c.rounded(Rect(pad, y, width, 1.), 0., mix(c.bg, c.ink, 0.08));
            }
            let age = self.zap_age(i);
            let cx = pad + 16.;
            if let Some(logos) = &self.editor.logos {
                if age < 0.92 {
                    logos.wave(c, id, None, (cx, mid), 13., age);
                } else {
                    logos.draw(c, id, cx, mid, 13.);
                }
            }
            let sw = self.responsive(146., 174.);
            let left = edge - sw;
            let available = left - pad - 48.;
            c.text(
                entry.title,
                Rect(pad + 42., mid - 21., available, 23.),
                14.,
                true,
                c.ink,
                0,
            );
            c.text(
                detail,
                Rect(pad + 42., mid + 1., available, 20.),
                12.,
                false,
                c.muted,
                0,
            );
            let step = (sw - 6.) / 2.;
            c.rounded(Rect(left, mid - 17., sw, 34.), 11., c.card);
            let t = ease(age);
            let selected = draft.selected[i];
            let right = if selected { 1. - t } else { t };
            c.rounded(
                Rect(left + 3. + step * right, mid - 14., step, 28.),
                8.,
                c.ink,
            );
            let names = if i < 2 {
                [
                    if cfg!(feature = "arch-desktop") {
                        "Прямой"
                    } else {
                        "Запрет"
                    },
                    "VPN",
                ]
            } else {
                ["VPN", "Авто"]
            };
            for (j, text) in names.iter().enumerate() {
                let a = Act::ZapChoice(i, j == 0);
                let r = Rect(left + 3. + step * j as f32, mid - 17., step, 34.);
                let ink = mix(c.muted, c.ink, self.heat(a));
                let fg = mix(ink, c.bg, if j == 0 { 1. - right } else { right });
                c.center(text, r, 12.5, true, fg);
                self.hits.push((r, a));
            }
        }
        let foot = h - 109.;
        c.rounded(Rect(pad, foot, width, 1.), 0., mix(c.bg, c.ink, 0.09));
        let message = self.message();
        let show_detail = c.width(message, 12., false) > width - 160.;
        let (first, second) = if show_detail {
            let at = message
                .match_indices(' ')
                .map(|(i, _)| i)
                .take_while(|&i| c.width(&message[..i], 12., false) < width - 6.)
                .last()
                .unwrap_or(message.len());
            (&message[..at], message[at..].trim_start())
        } else if cfg!(feature = "arch-desktop") {
            (
                if manual {
                    "Без VPN весь трафик идёт напрямую."
                } else {
                    "«Прямой» подключает сервис в обход VPN."
                },
                "Обработка HTTPS не затрагивает голосовой UDP.",
            )
        } else {
            (
                if manual {
                    "Без VPN работают только правила «Запрета»."
                } else {
                    "«Запрет» пускает трафик напрямую, вне VPN."
                },
                "«Авто» следует правилам из «Маршрутов».",
            )
        };
        for (i, line) in [first, second].into_iter().enumerate() {
            c.text(
                line,
                Rect(pad, foot + 7. + 20. * i as f32, width, 21.),
                12.,
                false,
                if show_detail { c.ink } else { c.muted },
                0,
            );
        }
        let label = if needs_restart {
            "Переподключить"
        } else {
            "Сохранить"
        };
        let button_width = if needs_restart { 146. } else { 112. };
        self.button(
            c,
            Rect(edge - button_width, h - 50., button_width, 35.),
            Act::ZapSave,
            label,
            true,
            true,
            13.,
        );
        let msg = if !show_detail && !self.message().is_empty() {
            self.message()
        } else if dirty {
            "Примените изменения"
        } else if self.mode != Mode::Tun && draft.enabled && !manual {
            "Выберите VPN (TUN)"
        } else {
            if cfg!(feature = "arch-desktop") {
                "sing-box · TLS"
            } else {
                "Flowseal 2.0.0"
            }
        };
        c.text(
            msg,
            Rect(pad, h - 52., width - button_width - 8., 40.),
            12.,
            false,
            c.muted,
            0,
        );
    }
}
