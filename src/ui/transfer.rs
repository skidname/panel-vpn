use super::*;
use crate::{
    chrome::{self, Icon},
    routes::{self, Rules, CATALOG},
    zapret,
};
use std::path::Path;
pub const TRANSFER: usize = 7;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferAction {
    Open,
    Export,
    Import,
    Apply,
    Back,
    Undo,
    Prev,
    Next,
}
use TransferAction::*;

#[derive(Default)]
pub(super) struct Transfer {
    preview: Option<Rules>,
    undo: Option<Rules>,
    pub(super) page: usize,
}
impl App {
    pub fn file_dialog_allowed(&self) -> bool {
        self.page == TRANSFER && self.transfer.preview.is_none() && !self.busy
    }
    pub fn rules_file(&mut self, path: &Path, save: bool) {
        if !self.file_dialog_allowed() {
            return;
        }
        self.notice.clear();
        if save {
            match routes::transfer::write(path, &self.rules) {
                Ok(()) => self.notify("Файл правил сохранён"),
                Err(e) => self.notify(e),
            }
        } else {
            match routes::transfer::read(path) {
                Ok(rules) => {
                    self.transfer.preview = Some(rules);
                    self.transfer.page = 0;
                }
                Err(e) => self.notify(e),
            }
        }
    }
    fn set_rules(&mut self, rules: Rules, undo: bool) {
        let old = std::mem::replace(&mut self.rules, rules);
        if !self.remember() {
            self.rules = old;
            return;
        }
        self.transfer = Transfer {
            undo: (!undo).then_some(old),
            ..Default::default()
        };
        if self.active() || self.standalone.is_some() {
            self.notify("Сохранено. Вступит в силу при новом подключении");
        } else if undo {
            self.notify("Прежние правила восстановлены");
        } else if self.mode != Mode::Tun {
            self.notify("Готово. Для маршрутов выберите VPN (TUN)");
        } else {
            self.notify("Правила применены");
        }
    }
    pub(super) fn transfer_action(&mut self, a: TransferAction) {
        if a != Open && self.page != TRANSFER {
            return;
        }
        self.notice.clear();
        match a {
            Open => {
                self.transfer = Transfer::default();
                self.goto(TRANSFER);
            }
            Back => {
                if self.transfer.preview.take().is_none() {
                    self.goto(4);
                }
                self.transfer.page = 0;
            }
            Import | Export if self.file_dialog_allowed() => unsafe {
                PostMessageW(self.hwnd, crate::WM_RULES_FILE, usize::from(a == Export), 0);
            },
            Apply => {
                if let Some(rules) = self.transfer.preview.clone() {
                    self.set_rules(rules, false);
                }
            }
            Undo if self.transfer.preview.is_none() => {
                if let Some(rules) = self.transfer.undo.clone() {
                    self.set_rules(rules, true);
                }
            }
            Prev => self.transfer.page = self.transfer.page.saturating_sub(1),
            Next => self.transfer.page = self.transfer.page.saturating_add(1),
            _ => (),
        }
    }
    pub(super) fn transfer_page(&mut self, c: &Canvas) {
        if self.editor.logos.is_none() {
            self.editor.logos = Flags::logos();
        }
        let (w, h) = self.size();
        let pad = self.responsive(18., 28.);
        let width = w - 2. * pad;
        let edge = w - pad;
        let wide = w >= 750.;
        let mid = self.responsive(101., 103.);
        let preview = self.transfer.preview.is_some();
        let r = self.transfer.preview.as_ref().unwrap_or(&self.rules);
        let title = if preview {
            "Правила из файла"
        } else {
            "Перенос правил"
        };
        c.text(
            title,
            Rect(pad, mid - 20., width - 95., 40.),
            self.responsive(22., 27.),
            true,
            c.ink,
            0,
        );
        let back = Act::Transfer(Back);
        let back_rect = Rect(edge - 84., mid - 16., 84., 32.);
        c.rounded(back_rect, 16., mix(c.hi, c.ink, self.heat(back) * 0.07));
        c.center(
            if preview {
                "Отмена"
            } else {
                "Назад"
            },
            back_rect,
            13.,
            true,
            c.ink,
        );
        self.hits.push((back_rect, back));
        c.text(
            if preview {
                if cfg!(feature = "arch-desktop") {
                    "Заменит маршруты и настройки доступа."
                } else {
                    "Заменит маршруты и настройки «Запрета»."
                }
            } else {
                if cfg!(feature = "arch-desktop") {
                    "В файле только маршруты и настройки доступа."
                } else {
                    "В файле только маршруты и настройки «Запрета»."
                }
            },
            Rect(pad, mid + 21., width, 24.),
            13.,
            false,
            c.muted,
            0,
        );
        let top = mid + 55.;
        let right_width = if wide { width * 0.43 } else { width };
        let left_width = if wide {
            width - right_width - 42.
        } else {
            width
        };
        let right_x = edge - right_width;
        let count = if wide { 7 } else { 4 };
        let step = if wide { 41. } else { 34. };
        let mut ids: Vec<_> = (0..r.len()).filter(|&id| r.checked(id)).collect();
        ids.extend((CATALOG.len()..r.len()).filter(|&id| !r.checked(id)));
        let pages = ids.len().div_ceil(count).max(1);
        self.transfer.page = self.transfer.page.min(pages - 1);
        let page = self.transfer.page;
        let mode = if r.only {
            "Только выбранные через VPN"
        } else if r.selected.is_empty() {
            "Весь трафик через VPN"
        } else {
            "Выбранные без VPN"
        };
        c.rounded(Rect(pad, top, width, 1.), 0., c.line);
        let control = pad + left_width;
        c.text(
            mode,
            Rect(
                pad,
                top + 5.,
                left_width - if pages > 1 { 110. } else { 0. },
                32.,
            ),
            14.,
            true,
            c.ink,
            0,
        );
        if pages > 1 {
            c.center(
                &format!("{} / {}", page + 1, pages),
                Rect(control - 80., top + 5., 54., 32.),
                12.,
                false,
                c.muted,
            );
            for (x, a, mark, enabled) in [
                (control - 106., Prev, "‹", page > 0),
                (control - 26., Next, "›", page + 1 < pages),
            ] {
                let b = Rect(x, top + 8., 26., 26.);
                let a = Act::Transfer(a);
                if enabled {
                    c.rounded(b, 8., mix(c.card, c.hi, self.heat(a)));
                    self.hits.push((b, a));
                }
                c.center(mark, b, 17., true, if enabled { c.ink } else { c.line });
            }
        }
        if ids.is_empty() {
            c.text(
                "Нет отдельных правил",
                Rect(pad, top + 42., left_width, step),
                13.,
                false,
                c.muted,
                0,
            );
        }
        for (i, &id) in ids.iter().skip(page * count).take(count).enumerate() {
            let y = top + 40. + step * i as f32;
            let cy = y + step / 2.;
            let entry = CATALOG.get(id);
            if let (Some(_), Some(logos)) = (entry, &self.editor.logos) {
                logos.draw(c, id, pad + 12., cy, 10.);
            } else {
                chrome::icon(
                    c,
                    if r.key(id).contains('\\') {
                        Icon::Apps
                    } else {
                        Icon::Globe
                    },
                    pad + 12.,
                    cy,
                    c.muted,
                );
            }
            let label = entry.map_or_else(|| r.key(id), |e| e.title);
            let enabled = r.checked(id);
            c.text(
                label,
                Rect(pad + 32., y, left_width - 115., step),
                13.,
                true,
                c.ink,
                0,
            );
            let dest = if !enabled {
                "Выкл."
            } else if r.only {
                "VPN"
            } else {
                "Напрямую"
            };
            c.text(
                dest,
                Rect(control - 80., y, 80., step),
                12.,
                false,
                c.muted,
                2,
            );
        }
        let z = if wide { top } else { top + 184. };
        if wide {
            c.rounded(
                Rect(right_x - 21., top + 16., 1., h - top - 151.),
                0.,
                c.line,
            );
        } else {
            c.rounded(Rect(pad, z, width, 1.), 0., c.line);
        }
        c.text(
            if cfg!(feature = "arch-desktop") {
                "Прямой доступ вместе с VPN"
            } else {
                "Запускать «Запрет» вместе с VPN"
            },
            Rect(right_x, z + 6., right_width - 55., 29.),
            14.,
            true,
            c.ink,
            0,
        );
        c.text(
            if r.zap.enabled { "Да" } else { "Нет" },
            Rect(edge - 47., z + 6., 47., 29.),
            13.,
            true,
            if r.zap.enabled { c.ink } else { c.muted },
            2,
        );
        for i in 0..4 {
            let entry = zapret::item(i);
            let w = if wide {
                right_width
            } else {
                (right_width - 12.) / 2.
            };
            let x = right_x + if !wide && i % 2 == 1 { w + 12. } else { 0. };
            let row = if wide { i } else { i / 2 };
            let sh = if wide { 55. } else { 44. };
            let y = z + 40. + row as f32 * sh;
            let cy = y + sh * 0.5;
            if let (Some(id), Some(logos)) = (
                CATALOG.iter().position(|v| v.id == entry.id),
                &self.editor.logos,
            ) {
                logos.draw(c, id, x + 12., cy, 11.);
            }
            let dest = match (i < 2, r.zap.selected[i]) {
                (true, true) => {
                    if cfg!(feature = "arch-desktop") {
                        "Прямой"
                    } else {
                        "Запрет"
                    }
                }
                (false, false) => "Авто",
                _ => "VPN",
            };
            c.text(
                entry.title,
                Rect(x + 32., y, w - 96., sh),
                13.,
                true,
                c.ink,
                0,
            );
            let pill = Rect(x + w - 60., cy - 11., 60., 22.);
            c.rounded(pill, 7., c.card);
            c.center(dest, pill, 11.5, true, c.muted);
        }
        let paths = r.custom.iter().any(|k| k.contains('\\'));
        let note = if !self.message().is_empty() {
            self.message()
        } else if paths {
            "Проверьте пути к EXE на другом компьютере"
        } else if preview {
            "Серверы и подписки останутся без изменений"
        } else {
            "Серверы, подписки и ключи в файл не входят"
        };
        let footer = h - 112.;
        c.rounded(Rect(pad, footer, width, 1.), 0., c.line);
        c.text(
            note,
            Rect(pad, footer + 6., width, 34.),
            12.5,
            false,
            if self.message().is_empty() {
                c.muted
            } else {
                c.ink
            },
            0,
        );
        let y = h - 58.;
        if preview {
            self.button(
                c,
                Rect(edge - 168., y, 168., 38.),
                Act::Transfer(Apply),
                "Применить",
                true,
                true,
                14.,
            );
        } else {
            let bw = self.responsive(113., 140.);
            self.button(
                c,
                Rect(edge - bw * 2. - 10., y, bw, 38.),
                Act::Transfer(Export),
                "Экспорт",
                true,
                false,
                13.,
            );
            self.button(
                c,
                Rect(edge - bw, y, bw, 38.),
                Act::Transfer(Import),
                "Импорт",
                true,
                true,
                13.,
            );
            if self.transfer.undo.is_some() {
                self.button(
                    c,
                    Rect(pad, y, 144., 38.),
                    Act::Transfer(Undo),
                    "Вернуть прежние",
                    true,
                    false,
                    12.5,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn exercise(path: &Path) {
        let fake = json!({"profiles":[{"label":"Local","out":{"type":"vless","uuid":"test-private-id"}}],"sources":["https://server.example/secret"]});
        profiles::save("profiles.dat", &fake).unwrap();
        let original_file = std::fs::read(profiles::dir().join("profiles.dat")).unwrap();
        let mut a = App::new();
        let old = a.rules.clone();
        let imported = routes::transfer::read(path).unwrap();
        a.action(Act::Settings);
        a.action(Act::Transfer(Open));
        assert!(a.file_dialog_allowed());
        a.rules_file(path, false);
        assert!(a.transfer.preview.is_some() && a.rules == old && !a.file_dialog_allowed());
        a.action(Act::Cancel);
        assert!(a.rules == old && a.file_dialog_allowed());
        a.rules_file(path, false);
        a.action(Act::Transfer(Apply));
        assert!(a.rules == imported && App::new().rules == imported);
        assert!(a.data == fake && a.core.is_none() && a.standalone.is_none());
        let target = profiles::dir().join("roundtrip.panel");
        a.rules_file(&target, true);
        assert!(routes::transfer::read(&target).unwrap() == imported);
        let text = std::fs::read_to_string(&target).unwrap();
        assert!(
            !text.contains("secret") && !text.contains("private-id") && !text.contains("https://")
        );
        std::fs::remove_file(&target).unwrap();
        a.action(Act::Transfer(Undo));
        assert!(a.rules == old && App::new().rules == old);
        assert!(std::fs::read(profiles::dir().join("profiles.dat")).unwrap() == original_file);
        a.action(Act::Cancel);
        assert_eq!(a.page, 4);
    }
    #[test]
    fn preview_apply_and_undo_preserve_local_profiles() {
        let mut r = Rules::default();
        r.preset(1);
        r.add("example.test").unwrap();
        r.zap.enabled = true;
        r.zap.selected = [false, true, false, true];
        std::fs::create_dir_all(profiles::dir()).unwrap();
        let path = profiles::dir().join("test.panel");
        routes::transfer::write(&path, &r).unwrap();
        exercise(&path);
    }
    #[test]
    #[ignore = "requires PANEL_TEST_RULES, reads only the given file, uses a disposable local store"]
    fn check_import_file() {
        let p = std::env::var_os("PANEL_TEST_RULES").unwrap();
        exercise(Path::new(&p));
    }
}
