//! Wait only for this process's authenticated loopback controller. Startup
//! and the later test through the selected VPN server are separate steps.
use super::*;
use std::io;
use std::sync::atomic::Ordering;

const SLOW: &str = "Запуск VPN занял больше 30 с. Откройте консоль";
const UNAVAILABLE: &str = "Нет ответа от локального ядра. Откройте консоль";
const EXITED: &str = "Ядро завершило работу при запуске. Откройте консоль";
pub(super) const CANCELLED: &str = "Подключение отменено";

// Do not keep response text, the port or the controller token in diagnostics.
#[derive(Debug)]
enum Failure {
    Socket(&'static str, io::ErrorKind, Option<i32>),
    Http(u16),
    Invalid,
}
impl Failure {
    fn socket(stage: &'static str) -> impl Fn(io::Error) -> Self {
        move |e| Self::Socket(stage, e.kind(), e.raw_os_error())
    }
}
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Socket(step, kind, os) => {
                write!(f, "stage={step} error={kind:?} os_error={os:?}")
            }
            Self::Http(code) => write!(f, "stage=http status={code}"),
            Self::Invalid => f.write_str("stage=http invalid_response"),
        }
    }
}

fn remaining(until: Instant) -> Result<Duration, Failure> {
    let time = until.saturating_duration_since(Instant::now());
    if time.is_zero() {
        return Err(Failure::Socket("response", io::ErrorKind::TimedOut, None));
    }
    Ok(time)
}

impl Controller {
    // Limit the whole probe, even if a local listener accepts TCP but never
    // completes its HTTP response. Other API calls keep their longer limits.
    fn ready(&self, deadline: Instant, connect: Duration) -> Result<(), Failure> {
        let until = deadline.min(Instant::now() + Duration::from_millis(750));
        let mut sock = TcpStream::connect_timeout(
            &SocketAddr::from(([127, 0, 0, 1], self.port)),
            connect.min(remaining(until)?),
        )
        .map_err(Failure::socket("connect"))?;
        let request=zeroize::Zeroizing::new(format!(
            "GET /version HTTP/1.0\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\r\n",
            self.port,self.token
        ));
        sock.set_write_timeout(Some(remaining(until)?))
            .map_err(Failure::socket("write_timeout"))?;
        sock.write_all(request.as_bytes())
            .map_err(Failure::socket("write"))?;
        let mut buf = [0u8; 4096];
        let mut n = 0;
        while n < buf.len() {
            sock.set_read_timeout(Some(remaining(until)?))
                .map_err(Failure::socket("read_timeout"))?;
            let got = sock.read(&mut buf[n..]).map_err(Failure::socket("read"))?;
            if got == 0 {
                break;
            }
            n += got;
            let response = &buf[..n];
            let Some(split) = response.windows(4).position(|w| w == b"\r\n\r\n") else {
                continue;
            };
            let header = std::str::from_utf8(&response[..split]).map_err(|_| Failure::Invalid)?;
            let mut fields = header.lines().next().unwrap_or("").split_ascii_whitespace();
            if !matches!(fields.next(), Some("HTTP/1.0" | "HTTP/1.1")) {
                return Err(Failure::Invalid);
            }
            match fields.next().and_then(|s| s.parse::<u16>().ok()) {
                Some(200) => {}
                Some(code) => return Err(Failure::Http(code)),
                None => return Err(Failure::Invalid),
            }
            match serde_json::from_slice::<Value>(&response[split + 4..]) {
                Ok(v) if v["version"].as_str().is_some_and(|s| !s.is_empty()) => return Ok(()),
                Err(e) if e.is_eof() => continue,
                _ => return Err(Failure::Invalid),
            }
        }
        Err(Failure::Invalid)
    }
}

pub(super) fn wait(
    child: &mut Child,
    controller: &Controller,
    log: Option<&(Journal, u64)>,
    cancel: &AtomicBool,
    tun: bool,
) -> R<()> {
    let start = Instant::now();
    let deadline = start + Duration::from_secs(if tun { 30 } else { 9 });
    let mut next_log = Duration::from_secs(1);
    let mut attempts = 0u32;
    let trace = |detail: std::fmt::Arguments<'_>| {
        if let Some((journal, serial)) = log {
            journal.debug().event(format_args!(
                "s={serial} core.wait elapsed_ms={} {detail}",
                start.elapsed().as_millis()
            ));
        }
    };
    loop {
        if cancel.load(Ordering::Acquire) {
            trace(format_args!("cancelled"));
            return Err(CANCELLED);
        }
        match child.try_wait() {
            Ok(None) => {}
            Ok(Some(status)) => {
                trace(format_args!("exited code={:?}", status.code()));
                return Err(EXITED);
            }
            Err(e) => {
                trace(format_args!(
                    "process_check_failed os_error={:?}",
                    e.raw_os_error()
                ));
                return Err(FAIL);
            }
        }
        // Poll quickly during a normal start. Give slower Windows machines
        // longer than the old fixed 20 ms per TCP connection after that.
        let connect = if start.elapsed() < Duration::from_millis(250) {
            25
        } else {
            300
        };
        attempts += 1;
        let failure = match controller.ready(deadline, Duration::from_millis(connect)) {
            Ok(()) => {
                trace(format_args!("ready attempts={attempts}"));
                return Ok(());
            }
            Err(failure) => failure,
        };
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || matches!(failure, Failure::Http(401 | 403)) {
            trace(format_args!("failed attempts={attempts} {failure}"));
            return Err(if tun && left.is_zero() {
                SLOW
            } else {
                UNAVAILABLE
            });
        }
        if start.elapsed() >= next_log {
            trace(format_args!("pending attempts={attempts} {failure}"));
            next_log = next_log * 2;
        }
        let pause = if start.elapsed() < Duration::from_millis(500) {
            8
        } else {
            60
        };
        thread::sleep(left.min(Duration::from_millis(pause)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn local(port: u16) -> Controller {
        Controller {
            port,
            token: "test-controller".into(),
        }
    }

    #[test]
    fn slow_or_wrong_listener_is_not_ready() {
        for (msg, reason) in [
            ("HTTP/1.1 403 Forbidden\r\n\r\n", "status=403"),
            ("HTTP/1.1 200 OK\r\n\r\n<html>", "invalid_response"),
            ("HTTP/1.1 200 OK\r\n\r\n", "TimedOut"),
        ] {
            let socket = listen().unwrap();
            let client = local(socket.local_addr().unwrap().port());
            let responder = thread::spawn(move || {
                let (mut stream, _) = socket.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut request = [0; 512];
                let _ = stream.read(&mut request).unwrap();
                stream.write_all(msg.as_bytes()).unwrap();
                if reason == "TimedOut" {
                    thread::sleep(Duration::from_millis(650));
                }
            });
            let now = Instant::now();
            let err = client
                .ready(now + Duration::from_millis(300), Duration::from_millis(200))
                .unwrap_err();
            assert!(err.to_string().contains(reason), "{err}");
            assert!(now.elapsed() < Duration::from_millis(620));
            responder.join().unwrap();
        }
    }

    #[test]
    fn startup_distinguishes_exit_and_cancellation_from_timeout() {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .arg("--list")
            .creation_flags(0x08000000)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        child.wait().unwrap();
        let cancel = AtomicBool::new(true);
        assert_eq!(
            wait(&mut child, &local(0), None, &cancel, true),
            Err(CANCELLED)
        );
        cancel.store(false, Ordering::Release);
        assert_eq!(
            wait(&mut child, &local(0), None, &cancel, true),
            Err(EXITED)
        );
    }

    // Hold stdin open so the real controller becomes ready after the old
    // nine-second cutoff. No TUN, system proxy or external connection.
    #[test]
    #[ignore = "requires PANEL_TEST_CORE and takes ten seconds"]
    fn tun_wait_accepts_late_controller() {
        let reserved = listen().unwrap();
        let client = local(reserved.local_addr().unwrap().port());
        let mut child = Command::new(std::env::var_os("PANEL_TEST_CORE").unwrap())
            .args(["run", "-c", "stdin"])
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let journal = Journal::default();
        journal.debug().start().unwrap();
        let stderr = child.stderr.take().unwrap();
        let log = journal.clone();
        let reader = thread::spawn(move || log.read(1, stderr));
        let cfg = json!({
            "log":{"level":"debug","timestamp":false},
            "outbounds":[{"type":"block","tag":"tunnel"}],
            "experimental":{"clash_api":{"external_controller":format!("127.0.0.1:{}",client.port),"secret":client.token}}
        });
        let mut stdin = child.stdin.take().unwrap();
        let writer = thread::spawn(move || {
            thread::sleep(Duration::from_millis(9600));
            drop(reserved);
            stdin.write_all(cfg.to_string().as_bytes())
        });
        let start = Instant::now();
        let result = wait(
            &mut child,
            &client,
            Some(&(journal.clone(), 1)),
            &AtomicBool::new(false),
            true,
        );
        let elapsed = start.elapsed();
        let _ = child.kill();
        let _ = child.wait();
        reader.join().unwrap();
        journal.debug().stop().unwrap();
        let file = crate::profiles::dir().join("Logs/Panel-debug.log");
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::remove_file(file).unwrap();
        writer.join().unwrap().unwrap();
        assert_eq!(result, Ok(()), "{text}");
        assert!(elapsed > Duration::from_secs(9));
        assert!(
            text.contains("pending attempts=") && text.contains("ready attempts="),
            "{text}"
        );
        assert!(text.contains("core.stage=controller_listening"), "{text}");
        assert!(!text.contains(&client.token));
        eprintln!("late local controller ready after {elapsed:?}");
    }
}
