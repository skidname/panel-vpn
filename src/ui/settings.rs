use super::*;
use crate::chrome::{self, Icon};

impl App {
    pub(super) fn update_banner(&mut self, c: &Canvas, y: f32) {
        let Some(r) = self.updates.banner() else {
            return;
        };
        let label = format!("Доступна Panel {}", r.version);
        let x = self.size().0 * 0.5 - 171.;
        let rect = Rect(x, y - 20., 342., 40.);
        c.rounded(rect, 20., mix(c.card, c.hi, self.heat(Act::UpdateDetails)));
        c.text(
            &label,
            Rect(x + 17., y - 20., 179., 40.),
            13.,
            true,
            c.ink,
            0,
        );
        self.hits
            .push((Rect(x, y - 20., 198., 40.), Act::UpdateDetails));
        self.button(
            c,
            Rect(x + 199., y - 15., 99., 30.),
            Act::Download,
            "Скачать",
            true,
            true,
            13.,
        );
        let col = mix(c.muted, c.ink, self.heat(Act::DismissUpdate));
        for d in [4., -4.] {
            c.stroke(&[(x + 315., y - d), (x + 323., y + d)], 1.5, col);
        }
        self.hits
            .push((Rect(x + 302., y - 17., 34., 34.), Act::DismissUpdate));
    }
    pub(super) fn settings(&mut self, c: &Canvas) {
        let (w, h) = self.size();

        let x = self.responsive(18., 28.);
        let right = w - x;
        let width = right - x;
        let top = self.responsive(124., 132.);
        let row = if self.updates.available.is_some() {
            self.responsive(44., 49.)
        } else {
            self.responsive(46., 51.)
        };
        let indent = self.responsive(28., 32.);
        let label_x = x + indent;
        let label_w = width - indent;
        let icon_color = if self.dark {
            mix(c.muted, c.bg, 0.30)
        } else {
            mix(c.muted, c.ink, 0.17)
        };
        let size = 14.;
        let detail_size = 12.5;
        c.text(
            "Настройки",
            Rect(x, 77., width - 247., top - 82.),
            self.responsive(22., 27.),
            true,
            c.ink,
            0,
        );
        self.button(
            c,
            Rect(right - 239., (top + 72.) / 2. - 17., 137., 34.),
            Act::Transfer(TransferAction::Open),
            "Перенос правил",
            true,
            false,
            13.,
        );
        self.button(
            c,
            Rect(right - 94., (top + 72.) / 2. - 17., 94., 34.),
            Act::Cancel,
            "Готово",
            true,
            false,
            13.,
        );
        for (i, (act, icon, title, detail, enabled)) in [
            (
                Act::Tray,
                Icon::Tray,
                "Оставлять Panel в трее",
                "При закрытии окна VPN продолжит работать",
                self.close_to_tray,
            ),
            (
                Act::AlwaysAdmin,
                Icon::Admin,
                (if cfg!(feature = "arch-desktop") {
                    "Запрашивать права для TUN"
                } else {
                    "Запускать от имени администратора"
                }),
                (if cfg!(feature = "arch-desktop") {
                    "VPN и прямой доступ используют polkit"
                } else {
                    "Windows запросит права при запуске Panel"
                }),
                self.always_admin,
            ),
            (
                Act::AutoUpdates,
                Icon::Updates,
                (if cfg!(feature = "arch-desktop") {
                    "Обновления Arch Linux"
                } else {
                    "Проверять обновления"
                }),
                (if cfg!(feature = "arch-desktop") {
                    "Устанавливайте новые пакеты через pacman"
                } else {
                    "При запуске и затем каждые 12 часов"
                }),
                self.updates.automatic,
            ),
            (
                Act::Experimental,
                Icon::Motion,
                "Экспериментальные анимации",
                "Плавный изгиб меню и кнопок при наведении",
                self.experimental,
            ),
            (
                Act::Debug,
                Icon::Terminal,
                "Режим отладки",
                if self.debug_enabled {
                    "Запись в Panel-debug.log"
                } else {
                    "Логи на этом ПК · Ctrl+Shift+D"
                },
                self.debug_enabled,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let y = top + i as f32 * row;
            let mid = y + row * 0.5;
            c.rounded(Rect(x, y, width, 1.), 0., c.line);
            let target = Rect(x, y, width, row);
            let available = label_w - 49. - if act == Act::Debug { 128. } else { 0. };
            let t = self.flex(act);
            chrome::icon(c, icon, x + 9., mid, mix(icon_color, c.ink, t * 0.3));
            c.text(
                title,
                Rect(label_x, mid - 22., available, 24.),
                size,
                true,
                c.ink,
                0,
            );
            c.text(
                detail,
                Rect(label_x, mid + 1., available, 21.),
                detail_size,
                false,
                c.muted,
                0,
            );
            let sx = right - 40.;
            c.elastic(
                Rect(sx, mid - 11., 40., 22.),
                11.,
                if enabled {
                    c.ink
                } else {
                    mix(c.card, c.muted, 0.42)
                },
                2. * t,
            );
            c.dot(
                sx + if enabled { 29. } else { 11. },
                mid,
                8.,
                if enabled { c.bg } else { 0xffffffff },
            );
            self.hits.push((target, act));
            if act == Act::Debug {
                self.button(
                    c,
                    Rect(right - 173., mid - 16., 118., 32.),
                    Act::LogsFolder,
                    "Папка логов",
                    true,
                    false,
                    12.5,
                );
            }
        }

        let y = top + row * 5.;
        c.rounded(Rect(x, y, width, 1.), 0., c.line);
        let mid = y + row * 0.5;
        chrome::icon(c, Icon::Apps, x + 9., mid, icon_color);
        let sw = self.responsive(145., 162.);
        c.text(
            "Ядро",
            Rect(label_x, mid - 22., label_w - sw - 4., 24.),
            size,
            true,
            c.ink,
            0,
        );
        let active = self.core.as_ref().map(Core::kernel);
        let detail = match active {
            Some(engine::Kernel::SingBox) => "Сейчас работает sing-box",
            Some(engine::Kernel::Xray) => "Сейчас работает Xray",
            None if cfg!(feature = "arch-desktop")
                && self.kernel == engine::Kernel::SingBox
                && self
                    .items()
                    .get(self.selected)
                    .is_some_and(|p| self.kernel.effective(&p["out"]) == engine::Kernel::Xray) =>
            {
                "Для этого сервера — Xray"
            }
            None if self.kernel == engine::Kernel::Xray
                && self.items().get(self.selected).is_some_and(|p| {
                    self.kernel.effective(&p["out"]) == engine::Kernel::SingBox
                }) =>
            {
                "Для этого сервера — sing-box"
            }
            None => "Для новых подключений",
        };
        c.text(
            detail,
            Rect(label_x, mid + 1., label_w - sw - 4., 21.),
            detail_size,
            false,
            c.muted,
            0,
        );
        c.rounded(Rect(right - sw, mid - 17., sw, 34.), 11., c.card);
        let step = (sw - 6.) * 0.5;
        for (i, k) in [engine::Kernel::SingBox, engine::Kernel::Xray]
            .into_iter()
            .enumerate()
        {
            let a = Act::Kernel(k);
            let r = Rect(right - sw + 3. + step * i as f32, mid - 14., step, 28.);
            let active = self.kernel == k;
            if active {
                c.rounded(r, 8., c.ink);
            }
            c.center(
                k.name(),
                r,
                12.5,
                true,
                if active {
                    c.bg
                } else {
                    mix(c.muted, c.ink, self.heat(a))
                },
            );
            self.hits.push((r, a));
        }
        let y = top + row * 6.;
        let end = h - 48.;
        c.rounded(Rect(x, y, width, 1.), 0., c.line);
        let title = if cfg!(feature = "arch-desktop") {
            "Panel 1.7.2 β4".to_owned()
        } else {
            format!("Panel {}", updates::VERSION)
        };
        chrome::icon(c, Icon::Version, x + 9., y + 28., icon_color);
        c.text(
            &title,
            Rect(label_x, y + 6., label_w - 142., 24.),
            size,
            true,
            c.ink,
            0,
        );
        let checking = self.updates.checking();
        if checking {
            c.text(
                "Проверяем…",
                Rect(right - 138., y + 11., 138., 34.),
                detail_size,
                false,
                c.muted,
                2,
            );
        } else {
            self.button(
                c,
                Rect(right - 118., y + 11., 118., 34.),
                Act::CheckUpdates,
                if cfg!(feature = "arch-desktop") {
                    "Релизы"
                } else {
                    "Проверить"
                },
                true,
                false,
                13.,
            );
        }
        let status = if let Some(e) = self.updates.error {
            e.to_string()
        } else if let Some(r) = &self.updates.available {
            format!(
                "Доступна версия {}  ·  {:.0} МБ",
                r.version,
                r.bytes as f64 / 1e6
            )
        } else if checking {
            "Ищем обновления на GitHub".into()
        } else if self.updates.checked {
            "Установлена последняя версия".into()
        } else {
            (if cfg!(feature = "arch-desktop") {
                "Предварительная версия для Arch Linux"
            } else {
                "Проверка обновлений на GitHub"
            })
            .into()
        };
        c.text(
            &status,
            Rect(label_x, y + 28., label_w - 125., 21.),
            detail_size,
            false,
            c.muted,
            0,
        );
        c.rounded(Rect(x, y + 56., width, 1.), 0., c.line);
        if let Some(r) = &self.updates.available {
            for (i, line) in r.summary.iter().take(3).enumerate() {
                let yy = y + 57. + i as f32 * 18.;
                c.stroke(&[(x, yy + 11.), (x + 6., yy + 11.)], 1.4, c.muted);
                c.text(
                    line,
                    Rect(x + 15., yy, width - 15., 22.),
                    13.,
                    false,
                    c.ink,
                    0,
                );
            }
            self.button(
                c,
                Rect(x, end - 45., 128., 36.),
                Act::Download,
                "Скачать",
                true,
                true,
                14.,
            );
            self.button(
                c,
                Rect(x + 137., end - 45., 140., 36.),
                Act::Changes,
                "Что нового",
                true,
                false,
                13.,
            );
        } else {
            chrome::icon(c, Icon::History, x + 9., y + 86., icon_color);
            c.text(
                "GitHub Releases",
                Rect(label_x, y + 64., label_w - 174., 44.),
                size,
                true,
                c.ink,
                0,
            );
            self.button(
                c,
                Rect(right - 169., y + 68., 169., 36.),
                Act::Changes,
                "История версий",
                true,
                false,
                13.,
            );
        }
        if self.message().is_empty() {
            let area = Rect(x + width / 2. - 95., h - 49., 190., 36.);
            c.center(
                "Выйти из Panel",
                area,
                13.,
                true,
                if self.dark { 0xffff706b } else { 0xffc12731 },
            );
            self.hits.push((area, Act::Exit));
        } else {
            c.center(
                self.message(),
                Rect(x, h - 49., width, 36.),
                13.,
                false,
                c.ink,
            );
        }
    }
}
