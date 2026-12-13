//! LFM3 chat template and native tool-call format, hard-coded (mirrors the GGUF's jinja template),
//! plus parsing of generated text into reasoning / content / tool calls.
use serde_json::{json, Map, Value};

pub const BOS: &str = "<|startoftext|>";
pub const TOOL_OPEN: &str = "<tool_call>";
pub const TOOL_CLOSE: &str = "</tool_call>";
pub const THINK_CLOSE: &str = "</think>";

/// Python `json.dumps` style (", " and ": " separators, no ASCII escaping), as the jinja `tojson` filter emits.
pub fn py_json(v: &Value) -> String {
    match v {
        Value::Array(a) => format!("[{}]", a.iter().map(py_json).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => format!(
            "{{{}}}",
            o.iter()
                .map(|(k, v)| format!("{}: {}", Value::String(k.clone()), py_json(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        _ => v.to_string(),
    }
}

fn render_value(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Null => "null".into(),
        Value::Object(_) | Value::Array(_) => py_json(v),
        _ => v.to_string(),
    }
}

fn content_text(c: &Value) -> String {
    match c {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .map(|i| match i {
                Value::String(s) => s.clone(),
                _ if i.get("type").and_then(Value::as_str) == Some("text") => {
                    i.get("text").and_then(Value::as_str).unwrap_or("").to_string()
                }
                _ => py_json(i),
            })
            .collect(),
        other => py_json(other),
    }
}

fn render_tool_calls(calls: &[Value]) -> String {
    let mut parts = vec![];
    for tc in calls {
        let f = tc.get("function").unwrap_or(tc);
        let name = f.get("name").and_then(Value::as_str).unwrap_or("");
        let args = match f.get("arguments") {
            Some(Value::String(s)) => serde_json::from_str::<Value>(s).unwrap_or(Value::Null),
            Some(v) => v.clone(),
            None => Value::Null,
        };
        let mut s = format!("<tool_call>\n<function={name}>\n");
        if let Value::Object(m) = &args {
            for (k, v) in m {
                s += &format!("<parameter={k}>\n{}\n</parameter>\n", render_value(v));
            }
        }
        s += "</function>\n</tool_call>";
        parts.push(s);
    }
    parts.join("\n\n")
}

/// Render the prompt text (including BOS and the generation prompt).
pub fn render_prompt(messages: &[Value], tools: &[Value], enable_thinking: bool) -> String {
    let mut out = String::from(BOS);
    let (mut sys, rest) = match messages.first() {
        Some(m) if m["role"] == "system" => (content_text(&m["content"]), &messages[1..]),
        _ => (String::new(), messages),
    };
    let lines: Vec<String> = tools
        .iter()
        .filter(|t| {
            let f = t.get("function").unwrap_or(t);
            !(f.get("defer_loading").and_then(Value::as_bool).unwrap_or(false)
                || t.get("defer_loading").and_then(Value::as_bool).unwrap_or(false))
        })
        .map(|t| {
            let f = t.get("function").unwrap_or(t);
            let mut m = Map::new();
            if let Value::Object(o) = f {
                for (k, v) in o {
                    if k != "defer_loading" {
                        m.insert(k.clone(), v.clone());
                    }
                }
            }
            py_json(&Value::Object(m))
        })
        .collect();
    if !lines.is_empty() {
        if !sys.is_empty() {
            sys += "\n\n";
        }
        sys += &format!("<tools>\n{}\n</tools>", lines.join("\n"));
    }
    if !sys.is_empty() {
        out += &format!("<|im_start|>system\n{sys}<|im_end|>\n");
    }
    let last_user = rest.iter().rposition(|m| m["role"] == "user");
    for (i, m) in rest.iter().enumerate() {
        let role = m["role"].as_str().unwrap_or("user");
        out += &format!("<|im_start|>{role}\n");
        match role {
            "assistant" => {
                let keep = last_user.is_none_or(|lu| i > lu);
                let thinking = ["thinking", "reasoning", "reasoning_content"]
                    .iter()
                    .find_map(|k| m.get(*k).filter(|v| !v.is_null()));
                let mut content = content_text(&m["content"]);
                if let (Some(t), true) = (thinking, keep) {
                    out += &format!("<think>{}</think>", t.as_str().unwrap_or(""));
                } else if keep && !content.contains(THINK_CLOSE) {
                    out += "<think></think>";
                }
                if !keep {
                    if let Some(p) = content.rfind(THINK_CLOSE) {
                        content = content[p + THINK_CLOSE.len()..].trim().to_string();
                    }
                    content = format!("<think></think>{content}");
                }
                out += &content;
                if let Some(Value::Array(tc)) = m.get("tool_calls") {
                    if !tc.is_empty() {
                        out += &render_tool_calls(tc);
                    }
                }
                out += "<|im_end|>\n";
            }
            "tool" => {
                let c = content_text(&m["content"]);
                if c.contains("<tool_response>") {
                    out += &c;
                } else {
                    out += &format!("<tool_response>\n{c}\n</tool_response>");
                }
                out += "<|im_end|>\n";
            }
            _ => {
                out += &content_text(&m["content"]);
                out += "<|im_end|>\n";
            }
        }
    }
    out += "<|im_start|>assistant\n";
    out += if enable_thinking { "<think>" } else { "<think></think>" };
    out
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Parsed {
    pub reasoning: Option<String>,
    pub content: String,
    pub tool_calls: Vec<ToolCall>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub name: String,
    pub arguments: Map<String, Value>,
}

/// Look up the declared JSON-schema type of a parameter.
fn param_type<'a>(tools: &'a [Value], func: &str, param: &str) -> Option<&'a str> {
    tools.iter().find_map(|t| {
        let f = t.get("function").unwrap_or(t);
        if f.get("name")?.as_str()? != func {
            return None;
        }
        f.get("parameters")?.get("properties")?.get(param)?.get("type")?.as_str()
    })
}

fn parse_param_value(raw: &str, ty: Option<&str>) -> Value {
    if ty == Some("string") {
        return Value::String(raw.to_string());
    }
    serde_json::from_str::<Value>(raw.trim()).unwrap_or_else(|_| Value::String(raw.to_string()))
}

pub fn parse_tool_block(block: &str, tools: &[Value]) -> Option<ToolCall> {
    let fs = block.find("<function=")?;
    let rest = &block[fs + "<function=".len()..];
    let name_end = rest.find('>')?;
    let name = rest[..name_end].trim().to_string();
    let body_end = rest.find("</function>").unwrap_or(rest.len());
    let mut body = &rest[name_end + 1..body_end.max(name_end + 1)];
    let mut args = Map::new();
    while let Some(p) = body.find("<parameter=") {
        let r = &body[p + "<parameter=".len()..];
        let ne = r.find('>')?;
        let pname = r[..ne].trim().to_string();
        let r2 = &r[ne + 1..];
        let (val, next) = match r2.find("</parameter>") {
            Some(e) => (&r2[..e], &r2[e + "</parameter>".len()..]),
            None => (r2, ""),
        };
        let val = val.strip_prefix('\n').unwrap_or(val);
        let val = val.strip_suffix('\n').unwrap_or(val);
        args.insert(pname.clone(), parse_param_value(val, param_type(tools, &name, &pname)));
        body = next;
    }
    Some(ToolCall { name, arguments: args })
}

/// Parse a full generation. `in_think`: the prompt ended with an open `<think>`.
pub fn parse_output(text: &str, in_think: bool, tools: &[Value]) -> Parsed {
    let mut p = Parsed::default();
    let mut rest = text;
    if in_think {
        match rest.find(THINK_CLOSE) {
            Some(i) => {
                let r = rest[..i].trim();
                if !r.is_empty() {
                    p.reasoning = Some(r.to_string());
                }
                rest = &rest[i + THINK_CLOSE.len()..];
            }
            None => {
                p.reasoning = Some(rest.trim().to_string());
                return p;
            }
        }
    }
    let (content, mut calls) = match rest.find(TOOL_OPEN) {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    p.content = content.trim().to_string();
    while let Some(i) = calls.find(TOOL_OPEN) {
        let after = &calls[i + TOOL_OPEN.len()..];
        let (blk, next) = match after.find(TOOL_CLOSE) {
            Some(e) => (&after[..e], &after[e + TOOL_CLOSE.len()..]),
            None => (after, ""),
        };
        if let Some(tc) = parse_tool_block(blk, tools) {
            p.tool_calls.push(tc);
        }
        calls = next;
    }
    p
}

pub fn tool_call_json(tc: &ToolCall, id: &str, index: Option<usize>) -> Value {
    let mut v = json!({"id": id, "type": "function",
        "function": {"name": tc.name, "arguments": Value::Object(tc.arguments.clone()).to_string()}});
    if let Some(i) = index {
        v["index"] = json!(i);
    }
    v
}

/// Incremental splitter for streaming: reasoning / content deltas, tool-call text held back.
pub struct StreamSplitter {
    phase: Phase,
    buf: String,
    pub tool_text: String,
}
#[derive(PartialEq, Clone, Copy)]
enum Phase {
    Think,
    Content,
    Tool,
}
#[derive(Debug, PartialEq)]
pub enum Delta {
    Reasoning(String),
    Content(String),
}

fn holdback(buf: &str, marker: &str) -> usize {
    (1..marker.len().min(buf.len() + 1))
        .rev()
        .find(|&n| buf.is_char_boundary(buf.len() - n) && buf.ends_with(&marker[..n]))
        .unwrap_or(0)
}

impl StreamSplitter {
    pub fn new(in_think: bool) -> Self {
        Self {
            phase: if in_think { Phase::Think } else { Phase::Content },
            buf: String::new(),
            tool_text: String::new(),
        }
    }
    pub fn push(&mut self, s: &str, finish: bool) -> Vec<Delta> {
        self.buf.push_str(s);
        let mut out = vec![];
        loop {
            match self.phase {
                Phase::Think => match self.buf.find(THINK_CLOSE) {
                    Some(i) => {
                        if i > 0 {
                            out.push(Delta::Reasoning(self.buf[..i].to_string()));
                        }
                        self.buf.drain(..i + THINK_CLOSE.len());
                        self.phase = Phase::Content;
                    }
                    None => {
                        let keep = if finish { 0 } else { holdback(&self.buf, THINK_CLOSE) };
                        let n = self.buf.len() - keep;
                        if n > 0 {
                            out.push(Delta::Reasoning(self.buf.drain(..n).collect()));
                        }
                        break;
                    }
                },
                Phase::Content => match self.buf.find(TOOL_OPEN) {
                    Some(i) => {
                        let c = self.buf[..i].trim_end().to_string();
                        if !c.is_empty() {
                            out.push(Delta::Content(c));
                        }
                        self.tool_text = self.buf[i..].to_string();
                        self.buf.clear();
                        self.phase = Phase::Tool;
                    }
                    None => {
                        let keep = if finish { 0 } else { holdback(&self.buf, TOOL_OPEN) };
                        let n = self.buf.len() - keep;
                        if n > 0 {
                            out.push(Delta::Content(self.buf.drain(..n).collect()));
                        }
                        break;
                    }
                },
                Phase::Tool => {
                    self.tool_text.push_str(&self.buf);
                    self.buf.clear();
                    break;
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_prompt() {
        let m = vec![json!({"role":"system","content":"S"}), json!({"role":"user","content":"hi"})];
        assert_eq!(
            render_prompt(&m, &[], true),
            "<|startoftext|><|im_start|>system\nS<|im_end|>\n<|im_start|>user\nhi<|im_end|>\n<|im_start|>assistant\n<think>"
        );
        assert!(render_prompt(&m, &[], false).ends_with("<think></think>"));
    }

    #[test]
    fn tools_and_history() {
        let tools = vec![
            json!({"type":"function","function":{"name":"f","description":"d","parameters":{"type":"object","properties":{"a":{"type":"string"}}}}}),
        ];
        let m = vec![
            json!({"role":"user","content":"u1"}),
            json!({"role":"assistant","content":"a1"}),
            json!({"role":"user","content":"u2"}),
            json!({"role":"assistant","content":"","tool_calls":[{"function":{"name":"f","arguments":"{\"a\": \"x\", \"n\": 3, \"o\": {\"k\": [1, 2]}}"}}]}),
            json!({"role":"tool","content":"res"}),
        ];
        let p = render_prompt(&m, &tools, true);
        assert!(p.starts_with("<|startoftext|><|im_start|>system\n<tools>\n{\"name\": \"f\", \"description\": \"d\", \"parameters\": {\"type\": \"object\", \"properties\": {\"a\": {\"type\": \"string\"}}}}\n</tools><|im_end|>\n"));
        assert!(p.contains("<|im_start|>assistant\n<think></think>a1<|im_end|>"));
        assert!(p.contains("<|im_start|>assistant\n<think></think><tool_call>\n<function=f>\n<parameter=a>\nx\n</parameter>\n<parameter=n>\n3\n</parameter>\n<parameter=o>\n{\"k\": [1, 2]}\n</parameter>\n</function>\n</tool_call><|im_end|>"));
        assert!(p.contains("<|im_start|>tool\n<tool_response>\nres\n</tool_response><|im_end|>\n"));
        assert!(p.ends_with("<|im_start|>assistant\n<think>"));
    }

    #[test]
    fn parse_tool_calls() {
        let tools = vec![
            json!({"function":{"name":"get_weather","parameters":{"properties":{"city":{"type":"string"},"days":{"type":"integer"}}}}}),
        ];
        let t = "</think>Sure.\n<tool_call>\n<function=get_weather>\n<parameter=city>\n42\n</parameter>\n<parameter=days>\n3\n</parameter>\n</function>\n</tool_call>\n\n<tool_call>\n<function=x>\n</function>\n</tool_call>";
        let p = parse_output(t, true, &tools);
        assert_eq!(p.content, "Sure.");
        assert_eq!(p.tool_calls.len(), 2);
        assert_eq!(p.tool_calls[0].arguments["city"], json!("42"));
        assert_eq!(p.tool_calls[0].arguments["days"], json!(3));
        assert_eq!(p.tool_calls[1].name, "x");
    }

    #[test]
    fn splitter_holds_back_markers() {
        let mut s = StreamSplitter::new(true);
        let mut got = vec![];
        for piece in ["think ", "</th", "ink>Hel", "lo <tool", "_call>\n<function=a>\n</function>\n</tool_call>"] {
            got.extend(s.push(piece, false));
        }
        got.extend(s.push("", true));
        assert_eq!(
            got,
            vec![Delta::Reasoning("think ".into()), Delta::Content("Hel".into()), Delta::Content("lo ".into())]
        );
        assert!(s.tool_text.starts_with("<tool_call>"));
    }
}
