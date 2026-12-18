//! sing-box owns the OS-facing listeners, DNS and policy. One private
//! loopback VLESS inbound per compatible outbound keeps TCP and UDP routed
//! through the same Xray instance, including batched latency probes.
use super::*;
use sha2::{Digest, Sha256};
use windows_sys::Win32::{
    NetworkManagement::IpHelper::*,
    Networking::WinSock::{AF_INET, AF_INET6, SOCKADDR_INET},
};

const START: &str = "Xray не запустился. Проверьте профиль и установку Panel";
const IFACE: &str = "Не удалось определить сетевой интерфейс для Xray";

include!("xray_kernel.rs");
fn interface(ip: IpAddr) -> Option<String> {
    unsafe {
        let mut addr: SOCKADDR_INET = zeroed();
        match ip {
            IpAddr::V4(v) => {
                addr.Ipv4.sin_family = AF_INET;
                addr.Ipv4.sin_addr.S_un.S_addr = u32::from_ne_bytes(v.octets());
            }
            IpAddr::V6(v) => {
                addr.Ipv6.sin6_family = AF_INET6;
                addr.Ipv6.sin6_addr.u.Byte = v.octets();
            }
        }
        let mut index = 0;
        let mut luid = zeroed();
        let mut alias = [0u16; 257];
        if GetBestInterfaceEx((&addr as *const SOCKADDR_INET).cast(), &mut index) != 0
            || ConvertInterfaceIndexToLuid(index, &mut luid) != 0
            || ConvertInterfaceLuidToAlias(&luid, alias.as_mut_ptr(), alias.len()) != 0
        {
            return None;
        }
        String::from_utf16(&alias[..alias.iter().position(|v| *v == 0)?])
            .ok()
            .filter(|s| !s.is_empty())
    }
}
include!("xray_config.rs");
pub(super) struct Runtime(Child);
impl Drop for Runtime {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
impl Runtime {
    pub fn running(&mut self) -> bool {
        matches!(self.0.try_wait(), Ok(None))
    }
    pub fn start(
        exe: PathBuf,
        cfg: &mut Value,
        tun: bool,
        job: HANDLE,
        cancel: &AtomicBool,
    ) -> R<Option<Self>> {
        let (config, sockets) = bridge(cfg, tun)?;
        if sockets.is_empty() {
            return Ok(None);
        }
        let mut file = std::fs::File::open(&exe).map_err(|_| "Рядом с Panel не найден xray.exe")?;
        let mut hash = Sha256::new();
        std::io::copy(&mut file, &mut hash).map_err(|_| START)?;
        if format!("{:x}", hash.finalize())
            != "1ca7a2cf61ba2c5d20b21a80d405b57933939751081cb289f07bd8ddf7cc3185"
        {
            return Err("Не удалось проверить xray.exe. Переустановите Panel");
        }
        let addr = sockets
            .last()
            .ok_or(START)?
            .local_addr()
            .map_err(|_| START)?;
        let bytes = zeroize::Zeroizing::new(serde_json::to_vec(&config).map_err(|_| START)?);
        let mut process = Self(
            Command::new(&exe)
                .current_dir(exe.parent().ok_or(START)?)
                .args(["run", "-format", "json", "-c", "stdin:"])
                .creation_flags(0x08000000)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|_| START)?,
        );
        if unsafe { AssignProcessToJobObject(job, process.0.as_raw_handle()) } == 0 {
            return Err(START);
        }
        drop(sockets);
        process
            .0
            .stdin
            .take()
            .ok_or(START)?
            .write_all(&bytes)
            .map_err(|_| START)?;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if cancel.load(std::sync::atomic::Ordering::Acquire) {
                return Err(startup::CANCELLED);
            }
            if !process.running() || Instant::now() >= deadline {
                return Err(START);
            }
            if TcpStream::connect_timeout(&addr, Duration::from_millis(45)).is_ok() {
                return Ok(Some(process));
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tun_binds_endpoint_without_changing_transport() {
        let o = json!({"type":"vless","tag":"tunnel","server":"host.example","server_port":443,"tls":{"enabled":true,"server_name":"sni.example"},"transport":{"type":"ws","path":"/ws","headers":{"Host":"cdn.example"}}});
        let mut cfg = config(&o, Mode::Tun, 1234, 1235, "unused");
        apply_endpoint(
            &mut cfg,
            0,
            "host.example",
            &["127.0.0.1".parse().unwrap(), "::1".parse().unwrap()],
        )
        .unwrap();
        let (x, _) = bridge(&mut cfg, true).unwrap();
        let r = &x["outbounds"][0];
        assert_eq!(r["settings"]["address"], "127.0.0.1");
        assert!(r["streamSettings"]["sockopt"]["interface"].is_string());
        assert_eq!(
            r["streamSettings"]["tlsSettings"]["serverName"],
            "sni.example"
        );
        assert_eq!(r["streamSettings"]["wsSettings"]["host"], "cdn.example");
        assert_eq!(
            cfg["outbounds"][0]["uuid"],
            x["inbounds"][0]["settings"]["clients"][0]["id"]
        );
        assert_eq!(
            Kernel::Xray.effective(&json!({"type":"shadowsocks","plugin":"v2ray-plugin"})),
            Kernel::SingBox
        );
    }
    #[test]
    #[ignore = "requires PANEL_TEST_CORE and matching xray.exe, loopback only"]
    fn xray_roundtrip() {
        let listener = listen().unwrap();
        let port = listener.local_addr().unwrap().port();
        let mock = thread::spawn(move || {
            let (mut client, _) = listener.accept().unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut hello = [0; 2];
            client.read_exact(&mut hello).unwrap();
            assert_eq!(hello[0], 5);
            client.read_exact(&mut vec![0; hello[1] as usize]).unwrap();
            client.write_all(&[5, 0]).unwrap();
            let mut request = [0; 10];
            client.read_exact(&mut request).unwrap();
            assert_eq!(request, [5, 1, 0, 1, 192, 0, 2, 1, 1, 187]);
            client
                .write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 1, 187])
                .unwrap();
            let mut data = [0; 4];
            client.read_exact(&mut data).unwrap();
            assert_eq!(&data, b"ping");
            client.write_all(b"pong").unwrap();
        });
        let exe = PathBuf::from(std::env::var_os("PANEL_TEST_CORE").unwrap());
        let o = json!({"type":"socks","tag":"tunnel","server":"127.0.0.1","server_port":port});
        let core = Core::launch(
            exe,
            None,
            None,
            Kernel::Xray,
            &AtomicBool::new(false),
            |p, c, k| Ok(config(&o, Mode::Local, p, c, k)),
        )
        .unwrap();
        assert_eq!(core.kernel(), Kernel::Xray);
        let mut stream = TcpStream::connect(("127.0.0.1", core.port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(6)))
            .unwrap();
        stream.write_all(&[5, 1, 0]).unwrap();
        let mut response = [0; 2];
        stream.read_exact(&mut response).unwrap();
        assert_eq!(response, [5, 0]);
        stream
            .write_all(&[5, 1, 0, 1, 192, 0, 2, 1, 1, 187])
            .unwrap();
        let mut reply = [0; 10];
        stream.read_exact(&mut reply).unwrap();
        assert_eq!(&reply[..2], &[5, 0]);
        stream.write_all(b"ping").unwrap();
        let mut echo = [0; 4];
        stream.read_exact(&mut echo).unwrap();
        assert_eq!(&echo, b"pong");
        mock.join().unwrap();
        core.close().unwrap();
    }
    #[test]
    #[ignore = "requires PANEL_TEST_CORE and matching xray.exe, loopback only"]
    fn xray_udp_roundtrip() {
        use std::net::UdpSocket;
        let exe = PathBuf::from(std::env::var_os("PANEL_TEST_CORE").unwrap());
        let uuid = id().unwrap();
        let cancel = AtomicBool::new(false);
        // A second isolated sing-box serves as the remote VLESS endpoint.
        let endpoint=Core::launch(exe.clone(),None,None,Kernel::SingBox,&cancel,|p,c,k|{
            let mut cfg=config(&json!({"type":"direct","tag":"tunnel"}),Mode::Local,p,c,k);
            cfg["inbounds"]=json!([{"type":"vless","listen":"127.0.0.1","listen_port":p,"users":[{"uuid":uuid}]}]);
            Ok(cfg)
        }).unwrap();
        let out = json!({"type":"vless","server":"127.0.0.1","server_port":endpoint.port,"tag":"tunnel","uuid":uuid});
        let core = Core::launch(exe, None, None, Kernel::Xray, &cancel, |p, c, k| {
            Ok(config(&out, Mode::Local, p, c, k))
        })
        .unwrap();
        let mut stream = TcpStream::connect(("127.0.0.1", core.port)).unwrap();
        let timeout = Some(Duration::from_secs(5));
        stream.set_read_timeout(timeout).unwrap();
        stream.write_all(&[5, 1, 0]).unwrap();
        let mut hello = [0; 2];
        stream.read_exact(&mut hello).unwrap();
        assert_eq!(hello, [5, 0]);
        stream.write_all(&[5, 3, 0, 1, 127, 0, 0, 1, 0, 0]).unwrap();
        let mut reply = [0; 10];
        stream.read_exact(&mut reply).unwrap();
        assert_eq!(&reply[..4], &[5, 0, 0, 1]);
        let relay = u16::from_be_bytes([reply[8], reply[9]]);
        let tx = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
        let rx = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
        tx.set_read_timeout(timeout).unwrap();
        rx.set_read_timeout(timeout).unwrap();
        let mut payload = vec![0, 0, 0, 1, 127, 0, 0, 1];
        payload.extend(rx.local_addr().unwrap().port().to_be_bytes());
        payload.extend(b"ping");
        tx.send_to(&payload, ("127.0.0.1", relay)).unwrap();
        let mut buf = [0; 64];
        let (n, from) = rx.recv_from(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"ping");
        rx.send_to(b"pong", from).unwrap();
        let n = tx.recv(&mut buf).unwrap();
        assert_eq!(&buf[10..n], b"pong");
    }
    #[test]
    #[ignore = "reads decoded three-profile test fixture from stdin, no outbound requests"]
    fn supplied_subscription() {
        let mut input = zeroize::Zeroizing::new(String::new());
        std::io::stdin().read_to_string(&mut input).unwrap();
        let data = crate::profiles::merge(&Value::Null, Some(&input)).unwrap();
        let profiles = data["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["out"].clone())
            .collect::<Vec<_>>();
        assert_eq!(profiles.len(), 3);
        assert!(profiles
            .iter()
            .any(|o| o["plugin"] == "v2ray-plugin" && o["udp_over_tcp"] == true));
        assert_eq!(
            profiles
                .iter()
                .filter(|o| Kernel::Xray.effective(o) == Kernel::Xray)
                .count(),
            2
        );
        let exe = PathBuf::from(std::env::var_os("PANEL_TEST_CORE").unwrap());
        for kernel in [Kernel::SingBox, Kernel::Xray] {
            let core = Core::launch(
                exe.clone(),
                None,
                None,
                kernel,
                &AtomicBool::new(false),
                |p, c, k| Ok(probe_config(&profiles, p, c, k)),
            )
            .unwrap();
            assert_eq!(core.kernel(), kernel);
            core.close().unwrap();
        }
    }
}
