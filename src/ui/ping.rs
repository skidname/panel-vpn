//! Compare the actual profiles without switching the user's VPN.
use super::*;
use std::sync::mpsc::TryRecvError;

const BATCH: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ResultMs {
    Pending,
    Delay(u64),
    NoReply,
}

impl ResultMs {
    pub(super) fn label(self) -> String {
        match self {
            Self::Pending => "Проверка…".into(),
            Self::Delay(ms) => format!("{ms} мс"),
            Self::NoReply => "Нет ответа".into(),
        }
    }
}

#[derive(Default)]
pub(super) struct Pings {
    pub(super) values: Vec<ResultMs>,
    replies: Option<Receiver<(usize, Option<u64>)>>,
    session: u64,
}

fn batch(
    exe: &std::path::Path,
    kernel: engine::Kernel,
    items: &[(usize, Value, Option<crate::country::ExitProbe>)],
    tx: &Sender<(usize, Option<u64>)>,
) -> bool {
    let profiles: Vec<_> = items.iter().map(|(_, out, _)| out.clone()).collect();
    let locate: Vec<_> = items.iter().map(|(_, _, probe)| probe.is_some()).collect();
    match Core::probes(exe.to_owned(), &profiles, &locate, kernel) {
        Ok((core, ports)) => std::thread::scope(|scope| {
            let mut tasks = Vec::new();
            for (id, (profile, _, probe)) in items.iter().enumerate() {
                let control = core.controller();
                let port = ports[id];
                tasks.push(scope.spawn(move || {
                    let delay = control.check_profile(id);
                    if tx.send((*profile, delay)).is_err() {
                        return false;
                    }
                    if let (Some(probe), Some(port)) = (probe, port) {
                        if delay.is_some() || cfg!(feature = "arch-desktop") {
                            probe.check(port);
                        }
                    }
                    true
                }));
            }
            tasks.into_iter().all(|t| t.join().unwrap_or(false))
        }),
        // A malformed profile must not prevent the others from being checked.
        Err(_) if items.len() > 1 => {
            let (left, right) = items.split_at(items.len() / 2);
            batch(exe, kernel, left, tx) && batch(exe, kernel, right, tx)
        }
        Err(_) => tx.send((items[0].0, None)).is_ok(),
    }
}

impl Pings {
    pub(super) fn start(
        items: &[Value],
        kernel: engine::Kernel,
        countries: &Countries,
        session: u64,
        active: Option<(usize, engine::Controller)>,
    ) -> Self {
        let mut jobs = Vec::new();
        let mut values = vec![ResultMs::Pending; items.len()];
        for (i, p) in items.iter().enumerate() {
            if active.as_ref().is_some_and(|(idx, _)| *idx == i) {
                continue;
            }
            if p["out"]["server"].as_str().is_none_or(str::is_empty) {
                values[i] = ResultMs::NoReply;
                continue;
            }
            // Never deduplicate by address. Two profiles can have different credentials,
            // transports, or routing even when both use the same host and port.
            jobs.push((i, p["out"].clone(), countries.probe(i)));
        }
        let (tx, rx) = channel();
        if let Some((id, controller)) = active {
            let tx = tx.clone();
            thread::spawn(move || {
                let _ = tx.send((id, controller.delay()));
            });
        }
        thread::spawn(move || {
            let exe = engine::core_path();
            if !exe.is_file() {
                return;
            }
            for chunk in jobs.chunks(BATCH) {
                if !batch(&exe, kernel, chunk, &tx) {
                    break;
                }
            }
        });
        Self {
            values,
            replies: Some(rx),
            session,
        }
    }

    pub(super) fn checking(&self) -> bool {
        self.replies.is_some()
    }

    pub(super) fn poll(
        &mut self,
        session: u64,
        active: Option<usize>,
        delay: &mut Option<u64>,
    ) -> bool {
        let Some(rx) = &self.replies else {
            return false;
        };
        let mut changed = false;
        loop {
            match rx.try_recv() {
                Ok((id, value)) => {
                    if Some(id) == active {
                        if self.session != session {
                            continue;
                        }
                        if value.is_some() {
                            *delay = value;
                        }
                    }
                    self.values[id] = value.map_or(ResultMs::NoReply, ResultMs::Delay);
                    changed = true;
                }
                Err(TryRecvError::Empty) => return changed,
                Err(TryRecvError::Disconnected) => {
                    self.replies = None;
                    for v in &mut self.values {
                        if *v == ResultMs::Pending {
                            *v = ResultMs::NoReply;
                        }
                    }
                    return true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checks_stay_with_their_profiles_and_session() {
        let (tx, rx) = channel();
        let mut p = Pings {
            values: vec![ResultMs::Pending; 3],
            replies: Some(rx),
            session: 9,
        };
        let mut delay = Some(52);
        tx.send((1, Some(107))).unwrap();
        tx.send((0, Some(68))).unwrap();
        p.poll(9, Some(0), &mut delay);
        assert_eq!(delay, Some(68));
        tx.send((0, Some(900))).unwrap();
        drop(tx);
        p.poll(10, Some(0), &mut delay);
        assert_eq!(delay, Some(68));
        assert_eq!(
            p.values,
            [ResultMs::Delay(68), ResultMs::Delay(107), ResultMs::NoReply]
        );
        assert!(!p.checking());
    }
}
