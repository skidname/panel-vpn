//! Public labels only. Never draw subscription paths, queries, or credentials.
use super::*;

#[derive(Default)]
pub(super) struct Sources {
    labels: Vec<(usize, String)>,
    pub selected: Option<usize>,
    page: usize,
}
impl Sources {
    pub fn from_data(data: &Value) -> Self {
        let mut labels = Vec::new();
        let urls = data["sources"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str);
        for (i, link) in urls.enumerate() {
            let host = url::Url::parse(link)
                .ok()
                .and_then(|u| u.domain().map(str::to_owned));
            let label = match host {
                Some(host) => format!("{} · {}", i + 1, host.trim_start_matches("www.")),
                None => format!("Подписка {}", i + 1),
            };
            labels.push((i + 1, label));
        }
        if data["profiles"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|p| Self::owns(p, 0))
        {
            labels.push((0, "Вручную".into()));
        }
        Self {
            labels,
            ..Self::default()
        }
    }
    fn owns(p: &Value, id: usize) -> bool {
        p["owners"]
            .as_array()
            .is_some_and(|v| v.iter().any(|n| n.as_u64() == Some(id as u64)))
    }
    pub fn multiple(&self) -> bool {
        self.labels.len() > 1
    }
    pub fn accepts(&self, p: &Value) -> bool {
        self.selected.is_none_or(|id| Self::owns(p, id))
    }
    pub fn label(&self, p: &Value) -> String {
        if !self.multiple() {
            return String::new();
        }
        self.labels
            .iter()
            .filter(|(i, _)| Self::owns(p, *i))
            .map(|(_, s)| s.as_str())
            .collect::<Vec<_>>()
            .join(" / ")
    }
    pub fn clear(&mut self) {
        self.selected = None;
        self.page = 0;
    }
}
impl App {
    pub(super) fn source_filter(&mut self, c: &Canvas, pad: f32) {
        if !self.sources.multiple() {
            return;
        }
        let width = self.size().0 - 2. * pad;
        let y = self.responsive(187., 201.);
        let all = 101.;
        let slots = if self.small { 2 } else { 4 };
        let pages = self.sources.labels.len().div_ceil(slots);
        let gap = 6.;
        let paged = pages > 1;
        let step = ((width - all - if paged { 68. } else { 0. })
            / slots.min(self.sources.labels.len()) as f32)
            .min(210.);
        let mut hits = Vec::with_capacity(slots + 3);
        let mut cell = |r: Rect, name: &str, a: Act, selected: bool| {
            let fill = if selected {
                c.ink
            } else {
                mix(c.card, c.hi, self.heat(a))
            };
            c.segment(r, 9., fill, self.flex(a));
            c.center(
                name,
                Rect(r.0 + 6., y, r.2 - 12., r.3),
                12.,
                true,
                if selected { c.bg } else { c.muted },
            );
            hits.push((r, a));
        };
        cell(
            Rect(pad, y, all, 29.),
            "Все профили",
            Act::Source(None),
            self.sources.selected.is_none(),
        );
        let page = self.sources.page % pages;
        for (idx, (id, name)) in self
            .sources
            .labels
            .iter()
            .skip(page * slots)
            .take(slots)
            .enumerate()
        {
            cell(
                Rect(pad + all + gap + idx as f32 * step, y, step - gap, 29.),
                name,
                Act::Source(Some(*id)),
                self.sources.selected == Some(*id),
            );
        }
        if paged {
            for (j, text) in ["‹", "›"].into_iter().enumerate() {
                cell(
                    Rect(pad + width - 62. + j as f32 * 33., y, 29., 29.),
                    text,
                    Act::SourcePage(if j == 0 {
                        (page + pages - 1) % pages
                    } else {
                        (page + 1) % pages
                    }),
                    false,
                );
            }
        }
        self.hits.extend(hits);
    }
    pub(super) fn change_source(&mut self, a: Act) {
        match a {
            Act::Source(id) => {
                self.sources.selected = id;
                self.offset = 0;
            }
            Act::SourcePage(page) => self.sources.page = page,
            _ => (),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separate_overlapping_subscriptions_and_manual_entries() {
        let mut a = App::new();
        a.data = json!({"sources":["https://first.example/private","https://first.example/secret?key=hidden"],"profiles":[
            {"label":"Berlin","owners":[1]},{"label":"Berlin","owners":[2]},{"label":"Shared","owners":[1,2]},{"label":"Local","owners":[0]}]});
        a.sources = Sources::from_data(&a.data);
        a.action(Act::Tab(1));
        assert_eq!(a.server_capacity(), if a.small { 5 } else { 10 });
        a.action(Act::Source(Some(1)));
        assert_eq!(a.visible(), vec![0, 2]);
        a.action(Act::Source(Some(2)));
        assert_eq!(a.visible(), vec![1, 2]);
        a.action(Act::Source(Some(0)));
        assert_eq!(a.visible(), vec![3]);
        assert_eq!(a.sources.label(&a.items()[1]), "2 · first.example");
        a.action(Act::Tab(0));
        a.open_picker();
        assert_eq!(a.picker_items().len(), 4);
    }
}
