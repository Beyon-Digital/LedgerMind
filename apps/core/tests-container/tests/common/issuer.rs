//! Shared test fixture: an ephemeral loopback RS256/JWKS issuer (Node) and an
//! environment guard that restores process variables on drop.
#![allow(dead_code)]

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::Value;

pub struct Environment(Vec<(&'static str, Option<OsString>)>);

impl Environment {
    pub fn set(values: &[(&'static str, &str)]) -> Self {
        let saved = values
            .iter()
            .map(|(key, _)| (*key, std::env::var_os(key)))
            .collect();
        for (key, value) in values {
            std::env::set_var(key, value);
        }
        Self(saved)
    }
}

impl Drop for Environment {
    fn drop(&mut self) {
        for (key, value) in self.0.drain(..) {
            match value {
                Some(value) => std::env::set_var(key, value),
                None => std::env::remove_var(key),
            }
        }
    }
}

pub struct Issuer {
    child: Child,
    port: u16,
    pub url: String,
    pub audience: String,
}

impl Issuer {
    pub fn start() -> Self {
        let script =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../scripts/ledger-studio-issuer.cjs");
        let mut child = Command::new("node")
            .arg(script)
            .args(["--port", "0"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("start synthetic loopback issuer (Node is required)");
        let stdout = child.stdout.take().expect("issuer stdout");
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let result = BufReader::new(stdout).read_line(&mut line).map(|_| line);
            let _ = sender.send(result);
        });
        let line = receiver
            .recv_timeout(Duration::from_secs(15))
            .expect("issuer readiness deadline")
            .expect("read issuer readiness metadata");
        let ready: Value = serde_json::from_str(&line).expect("issuer readiness JSON");
        Self {
            child,
            port: u16::try_from(ready["port"].as_u64().expect("issuer port")).unwrap(),
            url: ready["issuer"].as_str().expect("issuer URL").to_string(),
            audience: ready["audience"].as_str().expect("audience").to_string(),
        }
    }

    pub fn token(&self, options: Value) -> String {
        let body = options.to_string();
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).expect("connect issuer");
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        write!(
            stream,
            "POST /__test__/token HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            self.port,
            body.len(),
            body,
        )
        .expect("request token");
        let mut response = String::new();
        stream.read_to_string(&mut response).expect("receive token");
        let (headers, body) = response.split_once("\r\n\r\n").expect("issuer response");
        assert!(headers.starts_with("HTTP/1.1 200 "), "issuer token request failed");
        let body: Value = serde_json::from_str(body).expect("token JSON");
        body["access_token"].as_str().expect("access token").to_string()
    }
}

impl Drop for Issuer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

