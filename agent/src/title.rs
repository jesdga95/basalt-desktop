//! A chat's short title, written by the loaded model after its first reply, with thinking off.
use serde_json::{json, Value};

use crate::model::{request, Clients, Endpoint};

fn keep(w: &str) -> bool {
    let c: Vec<char> = w.chars().collect();
    let first_upper = c.iter().position(|x| x.is_ascii_uppercase());
    let two_upper = first_upper.is_some_and(|i| c[i + 1..].iter().any(|x| x.is_ascii_uppercase()));
    let lower_then_upper = c
        .iter()
        .position(|x| x.is_ascii_lowercase())
        .is_some_and(|i| c[i + 1..].iter().any(|x| x.is_ascii_uppercase()));
    two_upper || lower_then_upper || c.iter().any(|x| x.is_ascii_digit() || matches!(x, '.' | '_' | '/'))
}

fn case_first(w: &str, upper: bool) -> String {
    let mut c = w.chars();
    match c.next() {
        Some(f) if upper => f.to_uppercase().chain(c).collect(),
        Some(f) => f.to_lowercase().chain(c).collect(),
        None => String::new(),
    }
}

/// Sentence case, as everywhere in the UI: words after the first lose a leading capital, while acronyms (KV, GPU),
/// mixed-case names (vLLM) and file names (greet.py) stay as written.
pub fn sentence_case(title: &str) -> String {
    title
        .split(' ')
        .enumerate()
        .map(|(n, word)| {
            word.split('-')
                .enumerate()
                .map(|(k, w)| if keep(w) { w.to_string() } else { case_first(w, n == 0 && k == 0) })
                .collect::<Vec<_>>()
                .join("-")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn without_think(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(a) = rest.find("<think>") {
        out.push_str(&rest[..a]);
        match rest[a..].find("</think>") {
            Some(b) => rest = &rest[a + b + 8..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// The first line of a model's title answer, without quotes, a "Title:" lead or a final full stop.
pub fn clean_title(raw: &str) -> String {
    let t = without_think(raw);
    let line = t.trim().split('\n').next().unwrap_or("");
    let low = line.to_lowercase();
    let line = match low.strip_prefix("title") {
        Some(r) if r.trim_start().starts_with(':') => {
            let skip = line.len() - r.trim_start().len() + 1;
            line[skip..].trim_start()
        }
        _ => line,
    };
    let q = |c: char| matches!(c, '"' | '\'' | '*' | '`');
    let line = line.trim_start_matches(q).trim_end_matches(q).trim_end_matches(['.', '!']).trim();
    sentence_case(line).chars().take(60).collect()
}

/// A leading <think> block taken out of a reply.
fn body(content: &str) -> String {
    let t = content.trim_start();
    match t.strip_prefix("<think>") {
        Some(r) => r.find("</think>").map_or(String::new(), |e| r[e + 8..].trim_start().to_string()),
        None => content.to_string(),
    }
}

/// A 3 to 6 word title for a conversation, from its first question and reply; None when the model gives none.
pub async fn short_title(clients: &Clients, ep: &Endpoint, model: &str, turns: &[Value]) -> Option<String> {
    let q = turns.iter().find(|t| t["role"] == "user")?["content"].as_str()?;
    let a = turns.iter().find(|t| t["role"] == "assistant" && t["content"].as_str().is_some_and(|c| !c.is_empty()))?
        ["content"]
        .as_str()?;
    let cut = |s: &str| s.chars().take(1200).collect::<String>();
    let b = json!({
        "model": model, "max_tokens": 24, "reasoning_effort": "none", "chat_template_kwargs": {"enable_thinking": false},
        "messages": [
            {"role": "system", "content": "Write a title of 3 to 6 words for this conversation. Answer with the title alone."},
            {"role": "user", "content": format!("Question: {}\n\nReply: {}", cut(q), cut(&body(a)))},
        ],
    });
    let r = request(clients, ep, reqwest::Method::POST, "/v1/chat/completions", Some(&b)).await.ok()?;
    let t = clean_title(r["choices"][0]["message"]["content"].as_str().unwrap_or(""));
    (!t.is_empty()).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_are_cleaned_and_sentence_cased() {
        assert_eq!(clean_title("\"Fixing the greeting test.\"\nMore"), "Fixing the greeting test");
        assert_eq!(clean_title("Title: KV cache basics"), "KV cache basics");
        assert_eq!(clean_title("<think>hm</think>\n**Plan Three Days In Kyoto**"), "Plan three days in kyoto");
        assert_eq!(
            sentence_case("Fix greet.py Test For vLLM and GPU-bound Tasks"),
            "Fix greet.py test for vLLM and GPU-bound tasks"
        );
        assert_eq!(clean_title(&"word ".repeat(30)).chars().count(), 60);
    }
}
