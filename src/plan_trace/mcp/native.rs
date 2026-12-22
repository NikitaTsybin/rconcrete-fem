//! Only the local companion on loopback. No proxy, redirect or file access.
use super::*;
use std::{
    io::{Read, Write},
    net::TcpStream,
    sync::mpsc::{channel, Receiver, Sender},
    time::{Duration, Instant},
};

fn post(port: u16, route: &str, owner: &str, body: Value) -> Result<Value, String> {
    let mut stream = TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_secs(3),
    )
    .map_err(|_| "Запустите локальный сервер FEM на порту 8766")?;
    let timeout = Some(Duration::from_secs(15));
    stream
        .set_read_timeout(timeout)
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(timeout)
        .map_err(|e| e.to_string())?;
    let body = body.to_string();
    write!(stream,"POST /api/fem-mcp/{route} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Type: application/json\r\nAuthorization: Bearer {owner}\r\nContent-Length: {}\r\n\r\n{body}",body.len()).map_err(|e|e.to_string())?;
    let mut response = String::new();
    stream
        .take(1024 * 1024)
        .read_to_string(&mut response)
        .map_err(|e| e.to_string())?;
    let (head, data) = response
        .split_once("\r\n\r\n")
        .ok_or("Нет ответа от посредника FEM")?;
    if head.split_whitespace().nth(1) != Some("200") {
        return Err("Сеанс MCP закрыт или сервер недоступен".into());
    }
    serde_json::from_str(data).map_err(|e| e.to_string())
}
pub(super) struct Link {
    port: u16,
    rx: Receiver<Result<(Instant, Value), String>>,
    tx: Sender<Value>,
    code: Option<String>,
    owner: std::sync::Arc<std::sync::Mutex<Option<String>>>,
}
impl Drop for Link {
    fn drop(&mut self) {
        let port = self.port;
        if let Some(key) = self.owner.lock().unwrap().take() {
            std::thread::spawn(move || {
                let _ = post(port, "close", &key, json!({}));
            });
        }
    }
}
impl Link {
    pub(super) fn start(ctx: egui::Context) -> Self {
        Self::start_on(ctx, 8766)
    }
    pub(super) fn start_on(ctx: egui::Context, port: u16) -> Self {
        let (send, rx) = channel();
        let (tx, recv) = channel();
        let owner = std::sync::Arc::new(std::sync::Mutex::new(None));
        let slot = owner.clone();
        std::thread::spawn(move || {
            let run = || -> Result<(), String> {
                let init = post(port, "open", "", json!({}))?;
                let key = init["owner"]
                    .as_str()
                    .filter(|s| {
                        s.len() == 32
                            && s.bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                    })
                    .ok_or("Некорректный ответ MCP")?
                    .to_owned();
                *slot.lock().unwrap() = Some(key.clone());
                let mut since = Instant::now();
                let mut packet = init;
                loop {
                    let call = packet.get("call").is_some();
                    if send.send(Ok((since, packet))).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                    if call {
                        let Ok(reply) = recv.recv() else { break };
                        post(port, "reply", &key, reply)?;
                    }
                    if slot.lock().unwrap().is_none() {
                        break;
                    }
                    since = Instant::now();
                    packet = post(port, "poll", &key, json!({}))?;
                }
                Ok(())
            };
            if let Err(e) = run() {
                let _ = send.send(Err(e));
                ctx.request_repaint();
            }
            let old = slot.lock().unwrap().take();
            if let Some(key) = old {
                let _ = post(port, "close", &key, json!({}));
            }
        });
        Self {
            port,
            rx,
            tx,
            code: None,
            owner,
        }
    }
    pub(super) fn code(&self) -> Option<String> {
        self.code.clone()
    }
    pub(super) fn url(&self) -> String {
        format!("http://127.0.0.1:{}/api/fem-mcp/mcp", self.port)
    }
    pub(super) fn next(&mut self) -> Result<Option<Value>, String> {
        while let Ok(v) = self.rx.try_recv() {
            let (since, mut packet) = v?;
            self.code = packet["code"].as_str().map(str::to_owned);
            if let Some(call) = packet.get_mut("call") {
                if since.elapsed() > Duration::from_secs(20) {
                    return Err("Команда MCP просрочена. Подключитесь заново".into());
                }
                return Ok(Some(call.take()));
            }
        }
        Ok(None)
    }
    pub(super) fn reply(&self, value: Value) {
        let _ = self.tx.send(value);
    }
}
