//! End-to-end: start the real binary on the Salty GGUF and talk to it. Skipped when the model is absent.
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};

const GGUF: &str = "/mnt/nvme/models/salty-small/lfm3-ft/LFM3-1.7B-Salty-Q4_K_M.gguf";
const TOKENIZER: &str = "/mnt/nvme/models/salty-small/lfm3-ft/base/tokenizer.json";

fn http(port: u16, token: Option<&str>, path: &str, body: Option<&str>) -> (u16, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let auth = token.map(|t| format!("Authorization: Bearer {t}\r\n")).unwrap_or_default();
    let (m, b) = match body {
        Some(b) => ("POST", b),
        None => ("GET", ""),
    };
    write!(s, "{m} {path} HTTP/1.1\r\nHost: x\r\n{auth}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len()).unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    let code = out[9..12].parse().unwrap();
    (code, out.split("\r\n\r\n").nth(1).unwrap_or("").to_string())
}

#[test]
fn serve_chat_and_tool_call() {
    if !std::path::Path::new(GGUF).exists() || !std::path::Path::new(TOKENIZER).exists() {
        eprintln!("skipped: model files not present");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let tf = dir.path().join("token");
    std::fs::write(&tf, "test-token-0123456789abcdef").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tf, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let mut child = Command::new(env!("CARGO_BIN_EXE_basalt-salty"))
        .args(["--threads", "4", "serve", "--model", GGUF, "--tokenizer", TOKENIZER, "--token-file"])
        .arg(&tf)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let port: u16 = line.trim().strip_prefix("port=").unwrap().parse().unwrap();
    let t = Some("test-token-0123456789abcdef");

    let r = std::panic::catch_unwind(|| {
        assert_eq!(http(port, None, "/health", None).0, 200);
        assert_eq!(http(port, None, "/v1/models", None).0, 401);
        assert_eq!(http(port, Some("bad"), "/v1/models", None).0, 401);
        let (c, b) = http(
            port,
            t,
            "/v1/chat/completions",
            Some(r#"{"messages":[{"role":"user","content":"Say hi."}],"max_tokens":16,"temperature":0}"#),
        );
        assert_eq!(c, 200, "{b}");
        let v: serde_json::Value = serde_json::from_str(&b).unwrap();
        assert!(v["usage"]["completion_tokens"].as_u64().unwrap() > 0);
        assert!(v["choices"][0]["message"]["content"].is_string());
        let req = r#"{"messages":[{"role":"user","content":"What's the weather in Paris?"}],"temperature":0,"max_tokens":64,
            "tools":[{"type":"function","function":{"name":"get_weather","description":"Get weather","parameters":{"type":"object","properties":{"city":{"type":"string"}},"required":["city"]}}}]}"#;
        let (c, b) = http(port, t, "/v1/chat/completions", Some(req));
        assert_eq!(c, 200, "{b}");
        let v: serde_json::Value = serde_json::from_str(&b).unwrap();
        assert_eq!(v["choices"][0]["finish_reason"], "tool_calls", "{b}");
        assert_eq!(v["choices"][0]["message"]["tool_calls"][0]["function"]["name"], "get_weather");
    });
    let _ = child.kill();
    let _ = child.wait();
    r.unwrap();
}
